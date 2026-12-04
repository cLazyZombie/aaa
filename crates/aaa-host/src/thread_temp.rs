//! 마지막 사본을 가진 host만 종료된 자리의 임시 정리를 맡긴다. 경로 해석과 삭제는 해당 agent의 책임이다.
use std::sync::Arc;

use aaa_proto::{
    AgentRequest, AgentResponse, DeviceRole, ErrorBody, Launch, THREAD_TEMP_FEATURE, ThreadKind, ThreadStatus,
    ThreadTempTarget,
};

use crate::{
    AgentConn, Host,
    orch::{ThreadRec, internal},
};

const DAY_MS: u64 = 24 * 60 * 60 * 1000;

pub(crate) fn copied(r: &ThreadRec) -> bool {
    r.copy.as_deref() == Some("complete") && r.report_hash.is_some() && r.pending_report_hash.is_none()
}

fn eligible(r: &ThreadRec) -> bool {
    r.status == ThreadStatus::Resolved && r.kind != ThreadKind::Adopted && !r.task_clean.discard && copied(r)
}

fn targets(r: &ThreadRec, mid: &str, include_legacy: bool) -> Vec<ThreadTempTarget> {
    if !eligible(r) {
        return Vec::new();
    }
    let target = |cwd: Option<&str>, launch: Option<&Launch>| {
        let claude_session = launch.filter(|l| l.harness == "claude").and_then(|l| l.session_key.clone());
        Some(ThreadTempTarget {
            run: format!("{}/{}", r.project, r.id),
            cwd: cwd?.into(),
            claude_session,
            include_legacy,
        })
    };
    let mut out: Vec<_> = if r.machine_id == mid {
        target(r.cwd.as_deref(), r.launch.as_ref()).into_iter().collect()
    } else {
        Vec::new()
    };
    for place in r.left_places.iter().filter(|p| p.machine_id == mid && p.temp_copy_complete) {
        if let Some(item) = target(place.cwd.as_deref(), place.launch.as_ref())
            && !out.iter().any(|item2| item2.cwd == item.cwd)
        {
            out.push(item);
        }
    }
    out
}

async fn clean(conn: &AgentConn, target: ThreadTempTarget) -> Result<u64, ErrorBody> {
    match conn.request(AgentRequest::ThreadTempClean(target)).await? {
        AgentResponse::ThreadTempCleaned { removed } => Ok(removed),
        other => Err(internal(format!("thread 임시 정리 응답이 아니다: {other:?}"))),
    }
}

impl Host {
    pub(crate) async fn clean_thread_temp_at_resolve(&self, r: &ThreadRec) -> Vec<String> {
        let mut notes = Vec::new();
        let mut machines = vec![r.machine_id.as_str()];
        machines.extend(r.left_places.iter().map(|p| p.machine_id.as_str()));
        machines.sort_unstable();
        machines.dedup();
        for mid in machines {
            if !self.machine_feature(mid, THREAD_TEMP_FEATURE) {
                continue;
            }
            for target in targets(r, mid, false) {
                match self.live_conn(mid) {
                    Ok(conn) => match clean(&conn, target).await {
                        Ok(0) => {}
                        Ok(n) => notes.push(format!("thread 임시 폴더 {n}곳 정리")),
                        Err(e) => notes.push(e.message),
                    },
                    Err(e) => notes.push(format!("thread 임시 정리 보류: {}", e.message)),
                }
            }
        }
        notes
    }

    pub(crate) fn thread_temp_pass(self: &Arc<Self>) {
        let now = aaa_common::util::now_ms();
        let machines: Vec<_> = self
            .inner
            .lock()
            .unwrap()
            .machines
            .iter()
            .filter(|(_, m)| m.conn.is_some() && m.features.iter().any(|f| f == THREAD_TEMP_FEATURE))
            .map(|(mid, _)| mid.clone())
            .collect();
        for mid in machines {
            let key = format!("thread-temp-checked:{mid}");
            let schedule = || -> anyhow::Result<bool> {
                let last = self.db.meta(&key)?.and_then(|s| s.parse::<u64>().ok());
                if last.is_some_and(|ms| ms <= now && now - ms < DAY_MS) {
                    return Ok(false);
                }
                self.db.set_meta(&key, &now.to_string())?;
                Ok(true)
            };
            match schedule() {
                Ok(true) => {
                    let host = self.clone();
                    tokio::spawn(async move {
                        if let Err(e) = host.clean_resolved_thread_temp(&mid).await {
                            tracing::warn!(machine = %mid, error = %e.message, "thread 임시 정기 점검 보류");
                        }
                    });
                }
                Ok(false) => {}
                Err(e) => tracing::warn!(machine = %mid, error = %e, "thread 임시 정리 일정 기록 실패"),
            }
        }
    }

    async fn clean_resolved_thread_temp(&self, mid: &str) -> Result<(), ErrorBody> {
        let conn = self.live_conn(mid)?;
        for thread in self.db.threads(None).map_err(internal)? {
            let rec: ThreadRec = match serde_json::from_str(&thread) {
                Ok(rec) => rec,
                Err(e) => {
                    tracing::warn!(error = %e, "읽을 수 없는 thread를 임시 정리에서 보존");
                    continue;
                }
            };
            if targets(&rec, mid, true).is_empty() || rec.resolve_pending.is_some() {
                continue;
            }
            let Ok(_guard) = self.claim_thread(&rec.project, &rec.id) else { continue };
            let rec = match self.load(&rec.project, &rec.id) {
                Ok(rec) => rec,
                Err(e) => {
                    tracing::warn!(thread = %rec.id, error = %e.message, "임시 정리의 thread 재확인 실패");
                    continue;
                }
            };
            if rec.resolve_pending.is_some()
                || rec
                    .pane
                    .as_ref()
                    .is_some_and(|id| self.pane_view_of(id, DeviceRole::Local).is_some_and(|p| p.state.is_running()))
            {
                continue;
            }
            for target in targets(&rec, mid, true) {
                match clean(&conn, target).await {
                    Ok(0) => {}
                    Ok(n) => tracing::info!(thread = %rec.id, machine = %mid, removed = n, "thread 임시 자료 정리"),
                    Err(e) => {
                        tracing::warn!(thread = %rec.id, machine = %mid, error = %e.message, "thread 임시 정리 보류")
                    }
                }
                if self.live_conn(mid)?.generation != conn.generation {
                    return Ok(());
                }
            }
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn thread_temp_sweep_requires_copy_and_targets_the_original_machine() {
        let mut r =
            ThreadRec::starting("demo", "임시 자료", "m-now", "fake", aaa_proto::Role::Worker, ThreadKind::Dir, 1_000);
        r.id = "t-0001".into();
        r.cwd = Some("/work/current".into());
        r.report_hash = Some("copied".into());
        r.copy = Some("complete".into());
        r.left_places.push(crate::park::LeftPlace {
            machine_id: "m-old".into(),
            repo: None,
            cwd: Some("/work/old".into()),
            work_dir: None,
            branch: None,
            launch: None,
            temp_copy_complete: false,
        });
        for status in [ThreadStatus::Starting, ThreadStatus::Open, ThreadStatus::Parked, ThreadStatus::Failed] {
            r.status = status;
            assert!(targets(&r, "m-now", true).is_empty());
        }
        r.status = ThreadStatus::Resolved;
        assert_eq!(targets(&r, "m-now", false)[0].cwd, "/work/current");
        assert!(targets(&r, "m-old", true).is_empty());
        r.left_places[0].temp_copy_complete = true;
        assert_eq!(targets(&r, "m-old", true)[0].cwd, "/work/old");
        assert!(targets(&r, "m-other", true).is_empty());
        r.task_clean.discard = true;
        assert!(targets(&r, "m-now", true).is_empty());
        r.task_clean.discard = false;
        r.copy = Some("partial".into());
        assert!(targets(&r, "m-now", true).is_empty());
        r.copy = Some("complete".into());
        r.pending_report_hash = Some("new".into());
        assert!(targets(&r, "m-now", true).is_empty());
    }
}
