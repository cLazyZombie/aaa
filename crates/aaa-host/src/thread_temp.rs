//! 마지막 사본을 가진 host만 종료된 자리의 임시 정리를 맡긴다. 경로 해석과 삭제는 해당 agent의 책임이다.
use std::sync::Arc;

use aaa_proto::{
    ARTIFACT_FEATURE, AgentRequest, AgentResponse, ArtifactCheck, ArtifactCopy, ArtifactStatus, DeviceRole, ErrorBody,
    FrontResponse, Launch, THREAD_TEMP_FEATURE, THREAD_TEMP_SWEEP_FEATURE, TempSlot, TempSlotState, ThreadKind,
    ThreadStatus, ThreadTempSweep, ThreadTempTarget,
};

use crate::{
    AgentConn, Host,
    orch::{ThreadRec, internal},
};

const DAY_MS: u64 = 24 * 60 * 60 * 1000;
/// 끝난 thread의 전용 임시 자료와 주인 없는 칸을 두는 기간(사용자 12-18 q-7992 1A·q-7993 2C).
pub(crate) const TEMP_KEEP_MS: u64 = 3 * DAY_MS;
/// 명령으로 주인 없는 칸을 바로 지울 때도 막 시작한 thread의 칸을 오판하지 않게 둔다.
const SWEEP_NOW_IDLE_MS: u64 = 60 * 60 * 1000;
/// 끝낸 시각이 없는 옛 기록은 이 판이 처음 기한을 센 때부터 센다.
const EXPIRY_START: &str = "thread-temp-expiry-start";

/// 작업 폴더·빌드 후보·격리 홈 캐시가 아닌 `.t` 칸의 자료다. 보존 기한이 이 행에만 붙는다.
fn temp_row(name: &str) -> bool {
    !matches!(name, "작업 폴더" | "빌드 산출물 후보") && !name.ends_with("캐시")
}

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

/// 하루 점검이 이 머신에서 이 끝난 thread를 살필까. `expired`: 이 머신에 칸이 남았고 보존 기한(3일)이 지났다.
/// 기한이 지나면 사본이 없거나 데려온 폴더로 끝낸 thread의 칸도 살핀다(그 칸은 aaa가 만든 임시 자리다).
fn temp_visit(r: &ThreadRec, mid: &str, expired: bool) -> bool {
    r.status == ThreadStatus::Resolved
        && r.resolve_pending.is_none()
        && (r.kind != ThreadKind::Adopted || expired)
        && (expired
            || eligible(r)
            || r.task_clean.artifact_scan
            || r.task_clean.protected_worktree
            || r.task_clean.artifacts.contains_key(mid))
        && !artifact_targets(r, mid, true).is_empty()
}

async fn clean(conn: &AgentConn, target: ThreadTempTarget) -> Result<u64, ErrorBody> {
    match conn.request(AgentRequest::ThreadTempClean(target)).await? {
        AgentResponse::ThreadTempCleaned { removed } => Ok(removed),
        other => Err(internal(format!("thread 임시 정리 응답이 아니다: {other:?}"))),
    }
}

fn artifact_failure(reason: String) -> ArtifactStatus {
    ArtifactStatus {
        name: "산출물".into(),
        reason,
        bytes: None,
        attempted_at_ms: Some(aaa_common::util::now_ms()),
        expires_at_ms: None,
    }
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
    /// 끝난 thread의 `.t` 자료를 지울 시각.
    pub(crate) fn temp_deadline(&self, r: &ThreadRec) -> u64 {
        let start = r.task_clean.resolved_ms.unwrap_or_else(|| {
            let now = aaa_common::util::now_ms();
            match self.db.meta(EXPIRY_START) {
                Ok(Some(value)) => value.parse().unwrap_or(now),
                Ok(None) => {
                    if let Err(e) = self.db.set_meta(EXPIRY_START, &now.to_string()) {
                        tracing::warn!(error = %e, "임시 자료 보존 기한 시작 기록 실패");
                    }
                    now
                }
                Err(e) => {
                    tracing::warn!(error = %e, "임시 자료 보존 기한 시작을 읽지 못해 지금부터 센다");
                    now
                }
            }
        });
        start.saturating_add(TEMP_KEEP_MS)
    }

    async fn check_artifacts(
        &self,
        r: &ThreadRec,
        mid: &str,
        conn: &AgentConn,
        resolved: bool,
        expired: bool,
    ) -> Result<u64, ErrorBody> {
        let expired = resolved && expired;
        // 기한 삭제는 칸 대조(thread_temp_sweep.v1)를 아는 agent에서만 일어난다. 모르는 agent에는 예정 시각을 보이지 않는다.
        let deadline =
            (resolved && self.machine_feature(mid, THREAD_TEMP_SWEEP_FEATURE)).then(|| self.temp_deadline(r));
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
                clean_slot: resolved && (expired || may_clean_slot(r, mid, &target.cwd)),
                resolved,
                prune_account: resolved && index == 0,
                target,
                copies: Vec::new(),
                expired,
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
        if !expired && let Some(deadline) = deadline {
            for row in all.iter_mut().filter(|row| temp_row(&row.name)) {
                row.expires_at_ms = Some(deadline);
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
            && let Err(e) = self.check_artifacts(r, &r.machine_id, &conn, false, false).await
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
                    Ok(conn) => match self.check_artifacts(r, mid, &conn, true, false).await {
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

    /// host가 아는 모든 thread와 아직 끝나지 않은 thread. 기록 하나라도 읽지 못하면 판정하지 않는다.
    fn temp_runs(&self) -> Result<(Vec<String>, Vec<String>), ErrorBody> {
        let mut known = Vec::new();
        let mut open = Vec::new();
        for thread in self.db.threads(None).map_err(internal)? {
            let rec: ThreadRec = serde_json::from_str(&thread)
                .map_err(|e| internal(format!("thread 기록을 읽을 수 없어 임시 칸 판정을 멈춘다: {e}")))?;
            let run = format!("{}/{}", rec.project, rec.id);
            if rec.status != ThreadStatus::Resolved || rec.resolve_pending.is_some() {
                open.push(run.clone());
            }
            known.push(run);
        }
        Ok((known, open))
    }

    async fn sweep_temp(&self, conn: &AgentConn, apply: bool, min_idle_ms: u64) -> Result<Vec<TempSlot>, ErrorBody> {
        let (known, open) = self.temp_runs()?;
        let req = ThreadTempSweep { known, open, apply, min_idle_ms };
        match conn.request(AgentRequest::ThreadTempSweep(req)).await? {
            AgentResponse::ThreadTempSwept { slots } => Ok(slots),
            other => Err(internal(format!("임시 칸 점검 응답이 아니다: {other:?}"))),
        }
    }

    /// `aaa machine temp`: 한 머신의 `.t` 칸 목록. `apply`면 주인 없는 칸을 지운다(최근 1시간 안에 바뀐 칸은 남긴다).
    pub(crate) async fn machine_temp(
        &self,
        machine: &str,
        apply: bool,
        actor: &str,
    ) -> Result<FrontResponse, ErrorBody> {
        let mid = self.resolve_machine(Some(machine))?;
        if !self.machine_feature(&mid, THREAD_TEMP_SWEEP_FEATURE) {
            return Err(crate::err(
                aaa_proto::ErrorCode::Unavailable,
                format!("{machine}의 agent가 임시 칸 점검을 모른다(agent를 새 판으로 올린다)"),
            ));
        }
        let conn = self.live_conn(&mid)?;
        let mut slots = self.sweep_temp(&conn, apply, SWEEP_NOW_IDLE_MS).await?;
        for slot in slots.iter_mut().filter(|s| s.state == TempSlotState::Ended) {
            if let Some((project, id)) = slot.run.as_deref().and_then(aaa_proto::account_run_parts)
                && let Ok(rec) = self.load(project, id)
                && rec.status == ThreadStatus::Resolved
            {
                slot.expires_at_ms = Some(self.temp_deadline(&rec));
            }
        }
        if apply {
            let removed = slots.iter().filter(|s| s.removed).count();
            self.db.audit(actor, "machine_temp_sweep", &format!("{machine} {removed}"));
        }
        Ok(FrontResponse::MachineTemp { machine: self.machine_name(&mid), slots })
    }

    async fn clean_resolved_thread_temp(&self, mid: &str) -> Result<(), ErrorBody> {
        let conn = self.live_conn(mid)?;
        // 먼저 주인 없는 칸을 지우고, 이 머신에 칸이 남은 끝난 thread를 안다(기한이 지나면 사본과 무관하게 지운다).
        let mut ended = std::collections::HashSet::new();
        if self.machine_feature(mid, THREAD_TEMP_SWEEP_FEATURE) {
            match self.sweep_temp(&conn, true, TEMP_KEEP_MS).await {
                Ok(slots) => {
                    let removed: Vec<_> = slots.iter().filter(|s| s.removed).collect();
                    if !removed.is_empty() {
                        let bytes: u64 = removed.iter().filter_map(|s| s.bytes).sum();
                        tracing::info!(machine = %mid, removed = removed.len(), bytes, "주인 없는 임시 칸 정리");
                    }
                    for slot in slots.iter().filter(|s| s.note.is_some() && s.state == TempSlotState::Orphan) {
                        tracing::warn!(machine = %mid, path = %slot.path, note = ?slot.note, "주인 없는 임시 칸 보존");
                    }
                    ended.extend(slots.into_iter().filter(|s| s.state == TempSlotState::Ended).filter_map(|s| s.run));
                }
                Err(e) => tracing::warn!(machine = %mid, error = %e.message, "주인 없는 임시 칸 점검 보류"),
            }
        }
        let now = aaa_common::util::now_ms();
        for thread in self.db.threads(None).map_err(internal)? {
            let rec: ThreadRec = match serde_json::from_str(&thread) {
                Ok(rec) => rec,
                Err(e) => {
                    tracing::warn!(error = %e, "읽을 수 없는 thread를 임시 정리에서 보존");
                    continue;
                }
            };
            let expired = |rec: &ThreadRec| {
                ended.contains(&format!("{}/{}", rec.project, rec.id))
                    && self.machine_feature(mid, ARTIFACT_FEATURE)
                    && now >= self.temp_deadline(rec)
            };
            if !temp_visit(&rec, mid, expired(&rec)) {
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
                self.check_artifacts(&rec, mid, &conn, true, expired(&rec)).await?;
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

    fn ended(kind: ThreadKind) -> ThreadRec {
        let mut r = ThreadRec::starting("demo", "임시 자료", "m-now", "fake", aaa_proto::Role::Worker, kind, 1_000);
        r.id = "t-0001".into();
        r.cwd = Some("/work/current".into());
        r.status = ThreadStatus::Resolved;
        r
    }

    #[test]
    fn expired_temp_is_visited_without_copy_but_never_for_open_or_resolving_threads() {
        // 사본 없이 끝낸 thread: 기한 전에는 살피지 않고, 기한이 지나면 살핀다
        let mut r = ended(ThreadKind::Dir);
        r.copy = Some("partial".into());
        assert!(!temp_visit(&r, "m-now", false));
        assert!(temp_visit(&r, "m-now", true));
        assert!(!temp_visit(&r, "m-other", true));
        // 데려온 폴더도 aaa가 만든 칸만은 기한 뒤 지운다
        let mut adopted = ended(ThreadKind::Adopted);
        adopted.task_clean.artifact_scan = true;
        assert!(!temp_visit(&adopted, "m-now", false));
        assert!(temp_visit(&adopted, "m-now", true));
        r.resolve_pending = Some(Default::default());
        assert!(!temp_visit(&r, "m-now", true));
        r.resolve_pending = None;
        for status in [ThreadStatus::Starting, ThreadStatus::Open, ThreadStatus::Parked, ThreadStatus::Failed] {
            r.status = status;
            assert!(!temp_visit(&r, "m-now", true));
        }
    }

    fn lab() -> (Arc<crate::Host>, std::path::PathBuf) {
        let root = std::env::temp_dir().join(format!("aaa-temp-expiry-{}", aaa_common::util::new_id()));
        let mut cfg = aaa_config::HostConfig::default();
        cfg.projects.root = root.join("projects").to_string_lossy().into();
        cfg.notify.web_push = false;
        (crate::Host::open(cfg, root.join("host")).unwrap(), root)
    }

    #[test]
    fn temp_deadline_is_three_days_after_resolve_or_after_the_first_policy_run() {
        let (h, root) = lab();
        let mut r = ended(ThreadKind::Dir);
        r.task_clean.resolved_ms = Some(1_000);
        assert_eq!(h.temp_deadline(&r), 1_000 + 259_200_000);
        // 끝낸 시각이 없는 옛 기록은 처음 센 때부터 3일이다. 다음 점검도 같은 시작을 쓴다
        r.task_clean.resolved_ms = None;
        let before = aaa_common::util::now_ms();
        let first = h.temp_deadline(&r);
        assert!(first >= before + 259_200_000 && first <= aaa_common::util::now_ms() + 259_200_000);
        assert_eq!(h.temp_deadline(&r), first);
        drop(h);
        std::fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn temp_runs_stop_when_any_thread_record_is_unreadable() {
        let (h, root) = lab();
        let mut open = ended(ThreadKind::Dir);
        open.status = ThreadStatus::Open;
        h.db.thread_import("demo", "t-0001", "open", &serde_json::to_string(&open).unwrap()).unwrap();
        let mut resolving = ended(ThreadKind::Dir);
        resolving.id = "t-0002".into();
        resolving.resolve_pending = Some(Default::default());
        h.db.thread_import("demo", "t-0002", "resolved", &serde_json::to_string(&resolving).unwrap()).unwrap();
        let mut done = ended(ThreadKind::Dir);
        done.id = "t-0003".into();
        h.db.thread_import("demo", "t-0003", "resolved", &serde_json::to_string(&done).unwrap()).unwrap();
        let (mut known, mut open) = h.temp_runs().unwrap();
        known.sort();
        open.sort();
        assert_eq!(known, ["demo/t-0001", "demo/t-0002", "demo/t-0003"]);
        assert_eq!(open, ["demo/t-0001", "demo/t-0002"]);
        h.db.thread_import("demo", "t-0004", "open", "{broken").unwrap();
        assert!(h.temp_runs().is_err());
        drop(h);
        std::fs::remove_dir_all(root).unwrap();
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
