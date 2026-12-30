//! 작업 폴더 수명 밖에 남기는 시작 기록. 실제 파일을 다시 읽은 agent의 해시와 대조한다.
use super::Plan;
use crate::{
    AgentConn, Host,
    orch::{ThreadRec, internal},
};
use aaa_common::{private_file as private, util};
use aaa_proto::{AgentRequest, AgentResponse, ErrorBody};
use anyhow::{Context, Result, ensure};
use sha2::{Digest, Sha256};
use std::path::PathBuf;

pub(crate) struct Prepared {
    plan: Plan,
    dir: PathBuf,
    sizes: std::collections::BTreeMap<String, usize>,
}

impl Prepared {
    pub(crate) fn initial(&self) -> String {
        if self.plan.files.is_empty() { self.plan.text.clone() } else { String::new() }
    }

    fn record(&self, state: &str, text: &str, hash: &str) -> Result<()> {
        let p = &self.plan;
        let chars = text.chars().count();
        let data = serde_json::json!({
            "revision":p.revision,"state":state,"at_ms":util::now_ms(),"sha256":hash,
            "phase":p.phase,"selected":p.selected,"reasons":p.reasons,"warnings":p.warnings,
            "chars":chars,"bytes":text.len(),"estimated_tokens":chars.div_ceil(2),
            "task_chars":p.task_chars,"memory_chars":p.memory_chars,
            "rules":self.sizes,
        });
        private::write(&self.dir.join("manifest.json"), &serde_json::to_vec_pretty(&data)?)?;
        Ok(())
    }

    async fn publish(mut self, conn: &AgentConn, work: &str) -> Result<String> {
        let text = aaa_proto::fill_brief(&self.plan.text, work, "aaa");
        let hash = hex::encode(Sha256::digest(text.as_bytes()));
        let modern = !self.plan.files.is_empty();
        let quarantine = aaa_common::redact::has_secret_fragment(text.as_bytes());
        self.record("prepared", &text, &hash)?;
        if !quarantine {
            private::write(&self.dir.join("brief.md"), text.as_bytes())?;
            ensure!(util::sha256_file(&self.dir.join("brief.md"))? == hash, "host 사본 대조 실패");
        }
        if modern {
            let request = AgentRequest::ThreadRules {
                work_dir: work.into(),
                revision: self.plan.revision.clone(),
                brief: text.clone(),
                files: std::mem::take(&mut self.plan.files),
            };
            ensure!(
                serde_json::to_vec(&request)?.len() + 4096 < aaa_proto::MAX_FRAME,
                "규칙과 과제가 전송 상한을 넘는다"
            );
            let reply = conn.request(request).await.map_err(|e| anyhow::anyhow!("{}", e.message))?;
            ensure!(
                matches!(reply,AgentResponse::ThreadRulesWritten{sha256} if sha256==hash),
                "agent 전달본 대조 실패"
            );
        }
        let state = if quarantine {
            "quarantined"
        } else if modern {
            "verified"
        } else {
            "legacy-unverified"
        };
        self.record(state, &text, &hash)?;
        Ok(self.plan.revision)
    }
}

impl Host {
    fn archive_dir(&self, r: &ThreadRec) -> PathBuf {
        self.state.join("briefs").join(&r.project).join(&r.id)
    }

    pub(crate) fn prepare_brief(&self, r: &ThreadRec, plan: Result<Plan>) -> Result<Prepared, ErrorBody> {
        let run = || -> Result<Prepared> {
            let plan = plan?;
            let base = self.archive_dir(r);
            // 같은 프로젝트의 첫 작업 둘이 동시에 상위 폴더를 만들 수 있다.
            for path in [base.parent().unwrap().parent().unwrap(), base.parent().unwrap(), &base] {
                match private::new_directory(path) {
                    Ok(()) => (),
                    Err(e) if e.kind() == std::io::ErrorKind::AlreadyExists => private::verify_directory(path)?,
                    Err(e) => return Err(e.into()),
                }
            }
            let dir = base.join(&plan.revision);
            private::new_directory(&dir)?;
            let sizes = plan.files.iter().map(|(k, v)| (k.clone(), v.chars().count())).collect();
            let prepared = Prepared { plan, dir, sizes };
            prepared.record("created", &prepared.plan.text, "")?;
            if !prepared.plan.warnings.is_empty() {
                self.inbox_add(&r.project, "thread-state", &r.id, "brief warning", &prepared.plan.warnings.join(", "));
            }
            Ok(prepared)
        };
        run().map_err(|e| self.brief_failure(r, format!("{e:#}")))
    }

    pub(crate) async fn publish_brief(
        &self,
        r: &ThreadRec,
        conn: &AgentConn,
        prepared: Prepared,
        work: &str,
    ) -> Result<String, ErrorBody> {
        prepared.publish(conn, work).await.map_err(|e| self.brief_failure(r, format!("{e:#}")))
    }

    fn brief_failure(&self, r: &ThreadRec, reason: String) -> ErrorBody {
        let msg = format!("{} brief 준비 실패: {reason}", r.id);
        self.inbox_once(&r.project, "thread-state", &r.id, "brief failed", &msg);
        internal(msg)
    }

    pub(crate) fn brief_receipt(&self, r: &ThreadRec) {
        let Some(revision) = &r.brief_revision else { return };
        if r.brief_line.is_some() {
            return;
        }
        let save = || -> Result<()> {
            ensure!(aaa_proto::valid_rule_revision(revision), "잘못된 사본 판");
            let dir = self.archive_dir(r).join(revision);
            private::verify_directory(&dir).context("시작 사본 폴더 없음")?;
            private::write(&dir.join("delivered"), util::now_ms().to_string().as_bytes())?;
            Ok(())
        };
        if let Err(e) = save() {
            self.inbox_once(
                &r.project,
                "thread-state",
                &r.id,
                "brief receipt",
                &format!("{} 안내 수신 기록 실패: {e:#}", r.id),
            );
        }
    }
}
