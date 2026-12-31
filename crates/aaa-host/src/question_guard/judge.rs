//! 완료 답의 누락 후보만 판정한다. 원문은 호출 중 메모리에만 두고 거절·실패는 원래 알림으로 돌린다.
use super::{EVENT, Evidence, Host, REMINDER};
use aaa_proto::{
    AgentRequest, AgentResponse, QUESTION_JUDGE_FEATURE, QUESTION_JUDGE_SECS, QuestionJudge, QuestionVerdict,
    SecretText, TurnReply,
};
use regex::Regex;
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use std::{
    sync::{Arc, LazyLock},
    time::{Duration, Instant},
};

#[derive(Serialize, Deserialize)]
struct Notice {
    project: String,
    session: String,
    summary: String,
    diagnostic: String,
}

impl Notice {
    fn warn(&self, host: &Host) {
        host.inbox_once(&self.project, "coordinator-check", &self.session, EVENT, &self.summary);
        host.db.audit("question-guard", "missing_question_card", &self.diagnostic);
    }

    fn fallback(&self, host: &Host, why: &str) {
        self.warn(host);
        host.db.audit("question-guard", "question_judge_fallback", &format!("{} reason={why}", self.diagnostic));
    }
}

fn sensitive(text: &str) -> bool {
    static PRIVATE: LazyLock<Regex> = LazyLock::new(|| {
        Regex::new(concat!(
        r"(?i)-----BEGIN|\*{8}|비밀\s*(?:값|키|번호)|일회용\s*(?:번호|코드)|접속\s*키|개인\s*키|인증\s*(?:번호|코드)|암호|토큰|",
        r"authorization|bearer\s|cookie\s*[:=]|password|passwd|pwd\s*[:=]|otp\b|secret|api[ _-]?key|token\b|",
        r"(?:tskey-|gh[pousr]_|sk-|AKIA|xox[abpr]-)[a-z0-9_-]+|[a-z0-9_+=-]{32,}|",
        r"[0-9]{8,10}:AA[a-z0-9_-]+|[a-z]+://[^\s/]+@|[?&](?:key|code|sig|auth|session)=|/v/[a-z0-9_-]{12,}"
    )).unwrap()
    });
    PRIVATE.is_match(text) || aaa_common::redact::text(text) != text
}

impl Host {
    pub(super) fn judge_missing_card(
        self: &Arc<Self>,
        project: &str,
        mid: &str,
        session: &str,
        reply: &TurnReply,
        evidence: &Evidence,
    ) {
        let notice = Notice {
            project: project.into(),
            session: session.into(),
            summary: evidence.summary(REMINDER),
            diagnostic: format!("{project} pane={session} {}", evidence.diagnostic(reply.finished_ms)),
        };
        if !self.cfg.question_guard.enabled {
            return notice.warn(self);
        }
        if !self.machine_feature(mid, QUESTION_JUDGE_FEATURE) {
            return notice.fallback(self, "unsupported");
        }
        // 도구와 별개로 모델에 전달하기 전에 원문 전체를 검사한다.
        if sensitive(&reply.text) {
            return notice.fallback(self, "private");
        }
        let key = format!("question-judge:{project}:{}", hex::encode(Sha256::digest(reply.text.as_bytes())));
        // 재전송·동일 글은 실행 중이면 합치고, 끝났으면 이전 판정만 적용한다.
        let claim =
            serde_json::to_string(&notice).map_err(anyhow::Error::from).and_then(|v| self.db.insert_meta(&key, &v));
        match claim {
            Ok(true) => {}
            Ok(false) => {
                match self.db.meta(&key).ok().flatten().as_deref() {
                    Some("no") => {}
                    Some(pending) if pending.starts_with('{') => {}
                    _ => notice.warn(self),
                }
                return;
            }
            Err(_) => return notice.fallback(self, "storage"),
        }
        let Ok(slot) = self.question_judge.clone().try_lock_owned() else {
            self.finish_judgment(&key, &notice, Err("busy"), 0);
            return;
        };
        let host = Arc::clone(self);
        let mid = mid.to_owned();
        let text = reply.text.clone();
        tokio::spawn(async move {
            let _slot = slot;
            let start = Instant::now();
            let result = tokio::time::timeout(
                Duration::from_secs(QUESTION_JUDGE_SECS + 3),
                host.request_judgment(&notice.project, &mid, text),
            )
            .await
            .unwrap_or(Err("timeout"));
            host.finish_judgment(&key, &notice, result, start.elapsed().as_millis());
        });
    }

    async fn request_judgment(
        self: &Arc<Self>,
        project: &str,
        mid: &str,
        text: String,
    ) -> Result<QuestionVerdict, &'static str> {
        let cfg = &self.cfg.question_guard;
        if !QuestionJudge::valid_settings(&cfg.model, &cfg.effort) {
            return Err("settings");
        }
        let current = self.profile_config().map_err(|_| "settings")?;
        aaa_config::models::check_profile_model(&current.models, "claude", &cfg.model).map_err(|_| "disabled")?;
        let conn = self.live_conn(mid).map_err(|_| "offline")?;
        let token = self.question_judge_token(project, &cfg.model).await.map_err(|_| "account")?;
        let request =
            QuestionJudge { text: SecretText(text), token, model: cfg.model.clone(), effort: cfg.effort.clone() };
        match conn.request(AgentRequest::QuestionJudge(Box::new(request))).await {
            Ok(AgentResponse::QuestionJudged(answer)) if answer.valid() => Ok(answer),
            Ok(_) => Err("invalid"),
            Err(e) if e.code == aaa_proto::ErrorCode::Timeout => Err("timeout"),
            Err(_) => Err("runner"),
        }
    }

    fn finish_judgment(&self, key: &str, notice: &Notice, result: Result<QuestionVerdict, &str>, ms: u128) {
        let state = match result {
            Ok(v) => {
                let cfg = &self.cfg.question_guard;
                let tokens = |n: Option<u64>| n.map_or_else(|| "unknown".into(), |n| n.to_string());
                self.db.audit(
                    "question-guard",
                    "question_judged",
                    &format!(
                        "{} model={} effort={} yes={} reason={} elapsed_ms={ms} input_tokens={} output_tokens={}",
                        notice.diagnostic,
                        cfg.model,
                        cfg.effort,
                        v.yes,
                        v.reason,
                        tokens(v.input_tokens),
                        tokens(v.output_tokens)
                    ),
                );
                if v.yes {
                    notice.warn(self);
                    "yes"
                } else {
                    "no"
                }
            }
            Err(why) => {
                notice.fallback(self, why);
                "fallback"
            }
        };
        if let Err(e) = self.db.set_meta(key, state) {
            tracing::warn!("질문 판정 저장 실패: {e}");
        }
    }

    pub(crate) fn recover_question_judgments(&self) -> anyhow::Result<()> {
        for (key, value) in self.db.pending_question_judgments()? {
            let notice: Notice = serde_json::from_str(&value)?;
            self.finish_judgment(&key, &notice, Err("restart"), 0);
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn private_text_is_not_sent_even_outside_the_candidate_line() {
        for value in ["인증 코드", "비밀 번호", "Authorization", "api_key", "********", "접속 키"] {
            assert!(sensitive(&format!("기록 {value}\n\n다시 확인할까요?")));
        }
        let sample = aaa_test_support::token("registered-judge-test");
        aaa_common::redact::remember(&sample);
        assert!(sensitive(&sample[10..22]));
        assert!(!sensitive("[q-1234](#question=q-1234)에서 답해 주세요."));
    }
}
