//! 마지막 사본을 가진 host만 종료된 자리의 임시 정리를 맡긴다. 경로 해석과 삭제는 해당 agent의 책임이다.
use std::sync::Arc;

use aaa_proto::{
    ARTIFACT_FEATURE, AgentRequest, AgentResponse, ArtifactCheck, ArtifactCopy, ArtifactStatus, DeviceRole, ErrorBody,
    Launch, THREAD_TEMP_FEATURE, ThreadKind, ThreadStatus, ThreadTempTarget,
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
    artifact_targets(r, mid, include_legacy).into_iter().filter(|target| may_clean_slot(r, mid, &target.cwd)).collect()
}

fn artifact_targets(r: &ThreadRec, mid: &str, include_legacy: bool) -> Vec<ThreadTempTarget> {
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
    for place in r.left_places.iter().filter(|p| p.machine_id == mid) {
        if let Some(item) = target(place.cwd.as_deref(), place.launch.as_ref())
            && !out.iter().any(|item2| item2.cwd == item.cwd)
        {
            out.push(item);
        }
    }
    out
}

fn may_clean_slot(r: &ThreadRec, mid: &str, cwd: &str) -> bool {
    eligible(r)
        && ((r.machine_id == mid && r.cwd.as_deref() == Some(cwd))
            || r.left_places
                .iter()
                .any(|p| p.machine_id == mid && p.temp_copy_complete && p.cwd.as_deref() == Some(cwd)))
}

async fn clean(conn: &AgentConn, target: ThreadTempTarget) -> Result<u64, ErrorBody> {
    match conn.request(AgentRequest::ThreadTempClean(target)).await? {
        AgentResponse::ThreadTempCleaned { removed } => Ok(removed),
        other => Err(internal(format!("thread 임시 정리 응답이 아니다: {other:?}"))),
    }
}

fn artifact_failure(reason: String) -> ArtifactStatus {
    ArtifactStatus { name: "산출물".into(), reason, bytes: None, attempted_at_ms: Some(aaa_common::util::now_ms()) }
}

fn verified_copies<'a>(
    dir: &std::path::Path,
    versions: impl IntoIterator<Item = &'a str>,
    mut needs: Vec<ArtifactCopy>,
) -> Vec<ArtifactCopy> {
    // 이름이 같아도 불변 판의 실제 파일 내용이 일치해야 한다. 다음 점검에서도 다시 확인할 수 있다.
    needs.retain(|need| crate::library::safe_rel(&need.path));
    let mut verified = Vec::new();
    for version in versions {
        let mut index = 0;
        while index < needs.len() {
            let proof = &needs[index];
            let matches = crate::library::local_file(dir, version, &proof.path)
                .ok()
                .and_then(|(path, _)| aaa_common::util::sha256_file(&path).ok())
                .as_ref()
                == Some(&proof.sha256);
            if matches {
                verified.push(needs.swap_remove(index));
            } else {
                index += 1;
            }
        }
        if needs.is_empty() {
            break;
        }
    }
    verified
}

impl Host {
    async fn check_artifacts(
        &self,
        r: &ThreadRec,
        mid: &str,
        conn: &AgentConn,
        resolved: bool,
    ) -> Result<u64, ErrorBody> {
        let mut all = Vec::new();
        let mut removed = 0;
        for (index, target) in artifact_targets(r, mid, false).into_iter().enumerate() {
            let current = r.machine_id == mid && r.cwd.as_deref() == Some(target.cwd.as_str());
            if !resolved && !current {
                continue;
            }
            let protected_worktree = (resolved
                && if current {
                    r.task_clean.protected_worktree
                } else {
                    r.left_places.iter().any(|p| {
                        p.machine_id == mid
                            && p.repo.is_some()
                            && !p.temp_copy_complete
                            && p.cwd.as_deref() == Some(target.cwd.as_str())
                    })
                })
            .then(|| {
                if current && r.task_clean.discard {
                    "마지막 사본 없이 종료".into()
                } else {
                    "마지막 사본에 빠진 자료가 있다".into()
                }
            });
            let body = ArtifactCheck {
                protected_worktree,
                clean_slot: resolved && may_clean_slot(r, mid, &target.cwd),
                resolved,
                prune_account: resolved && index == 0,
                target,
                copies: Vec::new(),
            };
            let result = self.check_artifact_place(r, conn, body).await;
            match result {
                Ok((remaining, removed_slots)) => {
                    all.extend(remaining);
                    removed += removed_slots;
                }
                Err(e) => all.push(artifact_failure(e.message)),
            }
        }
        self.save_artifact_status(r, mid, all)?;
        Ok(removed)
    }

    fn save_artifact_status(&self, r: &ThreadRec, mid: &str, all: Vec<ArtifactStatus>) -> Result<(), ErrorBody> {
        let current = self.load(&r.project, &r.id)?;
        if current.task_clean.artifacts.get(mid).map(Vec::as_slice).unwrap_or_default() != all {
            self.update_rec(&r.project, &r.id, |row| {
                if row.cwd != r.cwd || row.machine_id != r.machine_id || row.status != r.status {
                    return;
                }
                if all.is_empty() {
                    row.task_clean.artifacts.remove(mid);
                } else {
                    row.task_clean.artifacts.insert(mid.into(), all);
                }
            })?;
        }
        Ok(())
    }

    async fn check_artifact_place(
        &self,
        r: &ThreadRec,
        conn: &AgentConn,
        mut body: ArtifactCheck,
    ) -> Result<(Vec<ArtifactStatus>, u64), ErrorBody> {
        let AgentResponse::ThreadArtifacts { remaining, removed_slots, needs_copies } =
            conn.request(AgentRequest::ThreadArtifacts(body.clone())).await?
        else {
            return Err(internal("산출물 점검 응답을 확인할 수 없다"));
        };
        if needs_copies.is_empty() {
            return Ok((remaining, removed_slots));
        }
        let project = r.project.clone();
        let thread = r.id.clone();
        let dir = self.project_dir(&project)?;
        let versions = self.db.report_ids(&project, &thread).map_err(internal)?;
        body.copies = tokio::task::spawn_blocking(move || {
            verified_copies(&dir, versions.iter().map(|v| v.id.as_str()), needs_copies)
        })
        .await
        .map_err(internal)?;
        if body.copies.is_empty() {
            return Ok((remaining, removed_slots));
        }
        // 캐시는 첫 조회에서 한 번만 점검했다. 이어지는 요청의 원본 회수 상태로 교체한다.
        let checked_cache = body.prune_account;
        body.prune_account = false;
        let AgentResponse::ThreadArtifacts { remaining: mut latest, removed_slots: more, .. } =
            conn.request(AgentRequest::ThreadArtifacts(body)).await?
        else {
            return Err(internal("산출물 회수 응답을 확인할 수 없다"));
        };
        if checked_cache {
            latest.extend(remaining.into_iter().filter(|row| row.name.ends_with("캐시")));
        }
        Ok((latest, removed_slots + more))
    }

    pub(crate) async fn check_artifacts_after_copy(&self, r: &ThreadRec) {
        if let Ok(conn) = self.live_conn(&r.machine_id)
            && let Err(e) = self.check_artifacts(r, &r.machine_id, &conn, false).await
        {
            tracing::warn!(thread = %r.id, error = %e.message, "산출물 사본 확인 보류");
        }
    }

    pub(crate) async fn clean_thread_temp_at_resolve(&self, r: &ThreadRec) -> Vec<String> {
        if r.kind == ThreadKind::Adopted {
            return Vec::new();
        }
        let mut notes = Vec::new();
        let mut machines = vec![r.machine_id.as_str()];
        machines.extend(r.left_places.iter().map(|p| p.machine_id.as_str()));
        machines.sort_unstable();
        machines.dedup();
        for mid in machines {
            if self.machine_feature(mid, ARTIFACT_FEATURE) {
                match self.live_conn(mid) {
                    Ok(conn) => match self.check_artifacts(r, mid, &conn, true).await {
                        Ok(0) => {}
                        Ok(n) => notes.push(format!("thread 임시 폴더 {n}곳 정리")),
                        Err(e) => notes.push(e.message),
                    },
                    Err(e) => {
                        let reason = format!("머신 연결 대기 · {}", e.message);
                        if let Err(save) = self.save_artifact_status(r, mid, vec![artifact_failure(reason.clone())]) {
                            tracing::warn!(thread = %r.id, error = %save.message, "산출물 정리 보류 기록 실패");
                        }
                        notes.push(reason);
                    }
                }
                continue;
            }
            if !eligible(r) || !self.machine_feature(mid, THREAD_TEMP_FEATURE) {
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
            if rec.status != ThreadStatus::Resolved
                || rec.kind == ThreadKind::Adopted
                || (!eligible(&rec)
                    && !rec.task_clean.artifact_scan
                    && !rec.task_clean.protected_worktree
                    && !rec.task_clean.artifacts.contains_key(mid))
                || artifact_targets(&rec, mid, true).is_empty()
                || rec.resolve_pending.is_some()
            {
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
            if rec.status != ThreadStatus::Resolved {
                continue;
            }
            if self.machine_feature(mid, ARTIFACT_FEATURE) {
                self.check_artifacts(&rec, mid, &conn, true).await?;
                if self.live_conn(mid)?.generation != conn.generation {
                    return Ok(());
                }
            }
            if !eligible(&rec) {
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
    fn artifact_delivery_is_confirmed_from_the_archived_bytes_on_a_later_request() {
        let dir = std::env::temp_dir().join(format!("aaa-artifact-proof-{}", aaa_common::util::new_id()));
        let current = dir.join("library/t-0001");
        let old = dir.join("library/r-0001");
        let new = dir.join("library/r-0002");
        for path in [&current, &old, &new] {
            std::fs::create_dir_all(path).unwrap();
        }
        std::fs::write(current.join("clip.mp4"), b"new").unwrap();
        std::fs::write(old.join("clip.mp4"), b"old").unwrap();
        let copy = ArtifactCopy {
            path: "clip.mp4".into(),
            sha256: aaa_common::util::sha256_file(&current.join("clip.mp4")).unwrap(),
        };
        assert!(verified_copies(&dir, ["r-0001"], vec![copy.clone()]).is_empty());
        std::fs::copy(current.join("clip.mp4"), new.join("clip.mp4")).unwrap();
        assert_eq!(verified_copies(&dir, ["r-0002", "r-0001"], vec![copy.clone()]), [copy]);
        std::fs::remove_dir_all(dir).unwrap();
    }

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
