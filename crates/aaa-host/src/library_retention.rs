//! host 사본만 정리한다. 운영 원본·실시간 등록 폴더·thread 기록은 건드리지 않는다(§8.212).
use aaa_proto::{ErrorBody, ErrorCode, FrontResponse, LibraryPruneEntry, LibraryPrunePlan, LibraryReport};

use std::collections::HashMap;

use aaa_common::file_space::FileKey;

use crate::library::manifest_path;
use crate::library_inventory::{LibraryCopy, unique_size};
use crate::{Host, err};

const DAY_MS: u64 = 86_400_000;
const EVERY_MS: u64 = 6 * 3_600_000;
const LAST_PASS: &str = "library_retention_last_pass";
const OVERFLOW: &str = "library_retention_overflow";

impl Host {
    /// 잘못된 새 설정이면 정리를 거부한다. 예전 한도로 돌아가 사본을 지우지 않는다.
    pub(crate) fn library_limits(&self) -> Result<(u64, u64), ErrorBody> {
        let cfg = self.profile_config().map_err(|e| {
            aaa_common::diagnostic::context(
                e,
                err(ErrorCode::BadRequest, "보고서 보존 설정을 읽지 못했다: aaa config check로 확인한다"),
            )
        })?;
        let days = cfg.projects.library_max_days;
        let bytes = cfg
            .projects
            .library_max_mb
            .checked_mul(1024 * 1024)
            .filter(|_| days.checked_mul(DAY_MS).is_some())
            .ok_or_else(|| err(ErrorCode::BadRequest, "보존 값이 너무 크다"))?;
        Ok((days, bytes))
    }

    pub(crate) fn protected_copy(&self, r: &LibraryReport) -> bool {
        if let Ok(Some(version)) = self.db.report_target(&r.project, &r.name) {
            let mut source = r.clone();
            source.name = version.source;
            return self.protected_copy(&source);
        }
        // t- 보고서는 thread가 없거나 읽지 못해도 안전하게 남긴다.
        if r.name.starts_with("t-") && self.load(&r.project, &r.name).map_or(true, |t| t.protects_report_copy()) {
            return true;
        }
        let versions = match self.db.report_ids(&r.project, &r.name) {
            Ok(versions) => versions,
            Err(source_error) => {
                aaa_common::diagnostic::observe(&source_error, "오류 뒤 기존 복구·거부 분기를 따른다");
                return true;
            }
        };
        // 복원·미확정 상태에서도 완료 기록의 첨부를 보호한다.
        self.db.archive_list(&r.project).map_or(true, |rows| {
            let names = crate::library_catalog::referenced_names(&rows);
            names.contains(&r.name) || versions.iter().any(|v| names.contains(&v.id))
        })
    }

    /// `count_cap`이면 진행 중 thread의 판 수 상한 밖 판을 기한·용량과 상관없이 후보로 넣는다(자동 정리·미리 보기·웹 실행).
    fn retention_plan(
        &self,
        project: Option<&str>,
        days: u64,
        limit: u64,
        count_cap: bool,
        now: u64,
    ) -> Result<LibraryPrunePlan, ErrorBody> {
        if let Some(p) = project {
            self.project_dir(p)?;
        }
        // --project로 후보를 제한해도 상한은 host 전체 합계다.
        let reports = self.library_inventory()?;
        // 보관한 판과 나눈 파일은 보관함 용량에 센다. 일반 사본을 지워도 풀리지 않는다.
        let archived_keys: std::collections::HashSet<_> =
            reports.iter().filter(|r| r.archived).flat_map(|r| r.files.iter().map(|(k, _)| *k)).collect();
        let none = std::collections::HashSet::new();
        let archived_size = unique_size(reports.iter().filter(|r| r.archived), &none);
        let size = unique_size(reports.iter().filter(|r| !r.archived), &archived_keys);
        let protected_size = unique_size(reports.iter().filter(|r| !r.archived && r.protected), &archived_keys);
        // 파일마다 그것을 가진 사본 수. 마지막 사본을 지울 때 그 바이트가 풀린다.
        let mut holders: HashMap<FileKey, (u32, u64)> = HashMap::new();
        for r in &reports {
            for (key, bytes) in &r.files {
                holders.entry(*key).or_insert((0, *bytes)).0 += 1;
            }
        }
        let mut plan = LibraryPrunePlan {
            size,
            archived_size,
            remaining_size: size,
            protected_size,
            max_size: limit,
            max_days: days,
            candidates: Vec::new(),
        };
        // 보호 사본만으로 상한을 넘어도 멈추지 않는다(t-2923): 보호 밖 사본을 아래 차례대로 정리하고 호출자가 경고한다.
        // 최신 이름과 그 r 판을 용량 때문에 절반만 지우면 남은 별칭이 옛 r 번호를 가리킬 수 있다.
        // 보관한 판은 별도 family라 이 묶음 삭제에도 들어가지 않는다.
        let mut families = std::collections::BTreeMap::new();
        for r in reports {
            families.entry((r.project.clone(), r.family.clone())).or_insert_with(Vec::new).push(r);
        }
        let mut families: Vec<_> = families.into_values().collect();
        for family in &mut families {
            family.sort_by_key(|r| r.name != r.family);
        }
        families.sort_by(|a, b| {
            let (a, b) = (&a[0], &b[0]);
            a.updated_at_ms
                .cmp(&b.updated_at_ms)
                .then_with(|| a.project.cmp(&b.project))
                .then_with(|| aaa_proto::cmp_short_ids(&a.family, &b.family))
        });
        let cutoff = now.saturating_sub(days.saturating_mul(DAY_MS));
        let mut capacity = Vec::new();
        let select = |family: Vec<LibraryCopy>,
                      reason: &str,
                      plan: &mut LibraryPrunePlan,
                      holders: &mut HashMap<FileKey, (u32, u64)>| {
            for r in family {
                let mut freed = 0u64;
                for (key, _) in &r.files {
                    if let Some(entry) = holders.get_mut(key) {
                        entry.0 = entry.0.saturating_sub(1);
                        if entry.0 == 0 && !archived_keys.contains(key) {
                            freed = freed.saturating_add(entry.1);
                        }
                    }
                }
                plan.remaining_size = plan.remaining_size.saturating_sub(freed);
                plan.candidates.push(LibraryPruneEntry {
                    project: r.project,
                    name: r.name,
                    size: freed,
                    reason: reason.into(),
                });
            }
        };
        for family in families {
            if family.iter().any(|r| r.archived || r.protected || project.is_some_and(|p| p != r.project)) {
                continue;
            }
            if count_cap && family.iter().all(|r| r.over_cap) {
                select(family, "판 수", &mut plan, &mut holders);
            } else if days > 0 && family[0].updated_at_ms < cutoff {
                select(family, "기한", &mut plan, &mut holders);
            } else {
                capacity.push(family);
            }
        }
        for family in capacity {
            if limit == 0 || plan.remaining_size <= limit {
                break;
            }
            select(family, "용량", &mut plan, &mut holders);
        }

        Ok(plan)
    }

    pub(crate) fn library_prune_preview(
        &self,
        project: Option<&str>,
        days: Option<u32>,
        now: u64,
    ) -> Result<LibraryPrunePlan, ErrorBody> {
        self.library_rescan()?;
        let _lock = self.library_ops.lock().unwrap();
        let (max_days, limit) = self.library_limits()?;
        self.retention_plan(project, days.map(u64::from).unwrap_or(max_days), limit, true, now)
    }

    /// 웹 「보고서 정리」 실행(관리 GUI W4, plan §8.343): 미리보기와 같은 판정(기한·용량)으로 다시 셈해, 후보가 사람이 본 목록
    /// (`expected`, `project/name`)과 같을 때만 지운다. 그 사이 사본이 바뀌었으면 하나도 지우지 않고 `conflict`다.
    pub(crate) fn library_prune_apply(
        &self,
        project: Option<&str>,
        days: Option<u32>,
        expected: &[String],
        now: u64,
        actor: &str,
    ) -> Result<FrontResponse, ErrorBody> {
        self.library_rescan()?;
        let _lock = self.library_ops.lock().unwrap();
        let (max_days, limit) = self.library_limits()?;
        let plan = self.retention_plan(project, days.map(u64::from).unwrap_or(max_days), limit, true, now)?;
        let mut found: Vec<String> = plan.candidates.iter().map(|c| format!("{}/{}", c.project, c.name)).collect();
        let mut seen = expected.to_vec();
        found.sort();
        seen.sort();
        if found != seen {
            return Err(err(
                ErrorCode::Conflict,
                format!("미리 본 뒤 정리 후보가 바뀌었다(지금 {}개): 다시 미리 보고 지운다", found.len()),
            ));
        }
        self.remove_copies(&plan, actor).map(|removed| FrontResponse::LibraryPruned { removed })
    }

    pub(crate) fn library_usage(&self) -> Result<FrontResponse, ErrorBody> {
        let (max_days, max_size) = self.library_limits()?;
        // 보여 주는 값이라 `library_ops`를 잡지 않는다. 지우는 판정은 아래 정리 경로가 새로 읽어 셈한다.
        let libraries = self.project_libraries()?;
        let mut reports = Vec::new();
        for library in &libraries {
            reports.extend(self.project_reports(library, false)?);
        }
        let inventory = self.library_copies(&libraries)?;
        let archived_keys: std::collections::HashSet<_> =
            inventory.iter().filter(|r| r.archived).flat_map(|r| r.files.iter().map(|(k, _)| *k)).collect();
        let none = std::collections::HashSet::new();
        Ok(FrontResponse::LibraryUsage {
            size: unique_size(inventory.iter().filter(|r| !r.archived), &archived_keys),
            archived_size: unique_size(inventory.iter().filter(|r| r.archived), &none),
            reports: reports.iter().filter(|r| !r.archived).count() as u32,
            live: reports.iter().filter(|r| r.live).count() as u32,
            problems: reports.iter().filter(|r| r.problem.is_some()).count() as u32,
            max_size,
            max_days,
            protected_size: unique_size(inventory.iter().filter(|r| !r.archived && r.protected), &archived_keys),
        })
    }

    fn remove_copies(&self, plan: &LibraryPrunePlan, actor: &str) -> Result<Vec<String>, ErrorBody> {
        let mut removed = Vec::new();
        let mut bytes = 0u64;
        // 도중에 실패해도 이미 지운 수·크기를 한 줄로 남긴다.
        let result = (|| {
            for r in &plan.candidates {
                // 정리는 개별 물리 사본 단위다. 보관한 r 판과 별칭의 다른 판을 함께 지우지 않는다.
                let version = self.db.report_target(&r.project, &r.name).map_err(crate::orch::internal)?.is_some();
                self.remove_report_copy(&r.project, &r.name, version)?;
                if version {
                    self.db.report_deleted(&r.project, &r.name).map_err(crate::orch::internal)?;
                }
                self.db.audit(actor, "library_prune", &format!("{}/{}", r.project, r.name));
                bytes = bytes.saturating_add(r.size);
                removed.push(format!("{}/{}", r.project, r.name));
            }
            Ok(())
        })();
        tracing::info!("보고서 사본 정리: {}개 · {}B", removed.len(), bytes);
        if !removed.is_empty() {
            self.reports_bump();
        }
        result?;
        Ok(removed)
    }

    fn remove_report_copy(&self, project: &str, name: &str, with_report: bool) -> Result<(), ErrorBody> {
        // 먼저 링크를 끝낸다. 파일 삭제 실패로 반쯤 남아도 공유 링크로 읽지 못한다.
        self.db.library_report_remove(project, name).map_err(crate::orch::internal)?;
        self.view_caps.lock().unwrap().retain(|_, c| c.project != project || c.thread != name);
        self.remove_report_files(project, name, with_report)
    }

    /// 호출자가 링크 폐기를 먼저 확정한다. 이 함수 안에서는 DB를 잠그거나 쓰지 않는다.
    pub(crate) fn remove_report_files(&self, project: &str, name: &str, with_report: bool) -> Result<(), ErrorBody> {
        let dir = self.project_dir(project)?;
        let _change = self.library_change(project, [name]);
        let dest = dir.join("library").join(name);
        if dest.exists() {
            let remove = if dest.is_dir() { std::fs::remove_dir_all(&dest) } else { std::fs::remove_file(&dest) };
            remove.map_err(|e| {
                aaa_common::diagnostic::context(
                    e,
                    err(ErrorCode::Unavailable, format!("보고서 {project}/{name} 사본 삭제 실패")),
                )
            })?;
        }
        let manifest = manifest_path(&dir, name);
        if manifest.exists() {
            std::fs::remove_file(manifest).map_err(|e| {
                aaa_common::diagnostic::context(
                    e,
                    err(ErrorCode::Unavailable, format!("보고서 {project}/{name} 목록 삭제 실패")),
                )
            })?;
        }
        let report = dir.join("threads").join(format!("{name}.md"));
        if with_report && (name.starts_with("t-") || crate::report_ids::number(name).is_some()) && report.exists() {
            std::fs::remove_file(report).map_err(|e| {
                aaa_common::diagnostic::context(
                    e,
                    err(ErrorCode::Unavailable, format!("보고서 {project}/{name} 본문 삭제 실패")),
                )
            })?;
        }
        Ok(())
    }

    pub(crate) fn library_prune_at(
        &self,
        project: Option<&str>,
        days: u32,
        now: u64,
        actor: &str,
    ) -> Result<FrontResponse, ErrorBody> {
        if days == 0 {
            return Err(err(ErrorCode::BadRequest, "정리 기준은 1일 이상이다"));
        }
        self.library_rescan()?;
        let _lock = self.library_ops.lock().unwrap();
        // 기존 수동 명령은 명시한 기한만 쓴다.
        let plan = self.retention_plan(project, u64::from(days), 0, false, now)?;
        self.remove_copies(&plan, actor).map(|removed| FrontResponse::LibraryPruned { removed })
    }

    /// 자동 정리 회차가 됐는가. ticker가 매번 물으므로 `library_ops`를 기다리지 않는다.
    pub(crate) fn library_retention_due(&self, now: u64) -> Result<bool, ErrorBody> {
        let last = self.db.meta(LAST_PASS).map_err(crate::orch::internal)?.and_then(|n| {
            n.parse::<u64>()
                .inspect_err(|error| {
                    aaa_common::diagnostic::observe(error, "선택 자료를 읽지 못해 기존 fallback을 쓴다")
                })
                .ok()
        });
        Ok(!last.is_some_and(|last| now >= last && now - last < EVERY_MS))
    }

    pub(crate) fn library_retention_pass_at(&self, now: u64) -> Result<FrontResponse, ErrorBody> {
        let skipped = || FrontResponse::LibraryPruned { removed: Vec::new() };
        if !self.library_retention_due(now)? {
            return Ok(skipped());
        }
        let lock = self.library_ops.lock().unwrap();
        if !self.library_retention_due(now)? {
            return Ok(skipped());
        }
        let (days, limit) = match self.library_limits() {
            Ok(limits) => limits,
            Err(error) => {
                self.db.set_meta(LAST_PASS, &now.to_string()).map_err(crate::orch::internal)?;
                return Err(error);
            }
        };
        let versions = self.library_version_cap();
        // 기한·용량을 꺼도 볼륨 여유와 진행 중 thread의 판 수 상한은 본다.
        for project in self.projects_all() {
            aaa_common::diagnostic::ignored(self.library_space_check(&project.name), "정지선 경고는 inbox로 남겼다");
        }
        if days == 0 && limit == 0 && versions == 0 {
            return Ok(skipped());
        }
        // 실패도 다음 정해진 회차에 확인한다. tick 사건마다 같은 실패를 재시도하지 않는다.
        self.db.set_meta(LAST_PASS, &now.to_string()).map_err(crate::orch::internal)?;
        drop(lock);
        // 지울 것을 고르기 전에 디스크를 새로 읽는다. 잠금 안에서는 그사이 바뀐 사본만 다시 읽는다.
        self.library_rescan()?;
        let _lock = self.library_ops.lock().unwrap();
        // 훑는 사이 저장한 한도가 있으면 그 값을 따른다.
        let (days, limit) = self.library_limits()?;
        let plan = self.retention_plan(None, days, limit, true, now)?;
        if limit > 0 && plan.protected_size > limit {
            if self.db.meta(OVERFLOW).map_err(crate::orch::internal)?.is_none() {
                let mut projects = self
                    .library_inventory()?
                    .into_iter()
                    .filter(|r| !r.archived && r.protected && !r.files.is_empty())
                    .map(|r| r.project)
                    .collect::<Vec<_>>();
                projects.sort();
                projects.dedup();
                for project in projects {
                    self.inbox_add(
                        &project,
                        "library-retention",
                        "host",
                        "protected-overflow",
                        &format!(
                            "보고서 보호 사본 {}B만으로 합계 상한 {}B를 넘었다. 보호 밖 사본을 오래된 것부터 정리한다",
                            plan.protected_size, limit
                        ),
                    );
                }
                self.db.set_meta(OVERFLOW, "1").map_err(crate::orch::internal)?;
            }
        } else {
            self.db.del_meta(OVERFLOW).map_err(crate::orch::internal)?;
        }
        self.remove_copies(&plan, "host").map(|removed| FrontResponse::LibraryPruned { removed })
    }
}
