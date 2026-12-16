//! task 저장소 칸(plan §8.330): 칸에 쓸 값 판정과 `--from-task` 시작의 저장소·머신 고르기.
//!
//! - 칸 값은 `project.toml` repos 경로의 마지막 이름이나 `작업 폴더`다. 경로를 받으면 이름으로 바꿔 적는다.
//! - 띄울 때는 그 이름을 가진 repos 줄(머신마다 경로가 다를 수 있다) 가운데 하나를 고른다. owner·`--machine`이 머신을 정했으면
//!   그 머신이고, 거기에 그 저장소가 없으면 거부한다. 정하지 않았으면 workspace 허용 → 독점 예약·착지 중 제외 → 덜 붐비는
//!   머신이다(`auto_machine_order`, 비중은 `machine_reserve.rs`).

use std::collections::HashMap;
use std::path::Path;

use aaa_proto::{Connection, ErrorBody, ErrorCode, ThreadKind, ThreadStatus};

use crate::orch::{StartArgs, ThreadRec};
use crate::project::Repo;
use crate::tasks::REPO_DIR;
use crate::{Host, err};

fn bad(m: impl Into<String>) -> ErrorBody {
    err(ErrorCode::BadRequest, m)
}

/// 저장소 경로의 마지막 이름(끝 구분자 무시, `\`도 구분자로 본다: Windows 머신 경로)
pub(crate) fn repo_name(path: &str) -> Option<&str> {
    let p = path.trim_end_matches(['/', '\\']);
    let name = p.rsplit(['/', '\\']).next()?;
    Path::new(name).file_name().and_then(|n| n.to_str()).filter(|n| !n.is_empty())
}

/// 칸에 쓸 수 있는 이름(겹치지 않게 project.toml에 적힌 차례)
pub(crate) fn repo_names(repos: &[Repo]) -> Vec<String> {
    let mut out: Vec<String> = Vec::new();
    for n in repos.iter().filter_map(|r| repo_name(&r.path)) {
        if crate::tasks::repo_like(n) && !out.iter().any(|x| x == n) {
            out.push(n.to_string());
        }
    }
    out
}

/// 칸 값 판정: `작업 폴더`, 저장소 이름, 또는 repos 경로(이름으로 바꾼다)
pub(crate) fn check_repo(repos: &[Repo], raw: &str) -> Result<String, String> {
    let raw = raw.trim();
    if raw == REPO_DIR {
        return Ok(raw.to_string());
    }
    let name = if raw.contains(['/', '\\']) {
        let r = repos
            .iter()
            .find(|r| r.path.trim_end_matches(['/', '\\']) == raw.trim_end_matches(['/', '\\']))
            .ok_or_else(|| format!("project.toml repos에 없는 경로다: {raw}"))?;
        repo_name(&r.path).ok_or_else(|| format!("저장소 경로에 이름이 없다: {}", r.path))?
    } else {
        raw
    };
    if !crate::tasks::repo_like(name) {
        return Err(format!("task 저장소 칸에 쓸 수 없는 이름이다(영문·숫자·`.`·`_`·`-`): {name}"));
    }
    let names = repo_names(repos);
    if !names.iter().any(|n| n == name) {
        let have = if names.is_empty() { "없음".to_string() } else { names.join(", ") };
        return Err(format!("project.toml repos에 없는 저장소다: {name}(있는 것: {have}, 또는 `{REPO_DIR}`)"));
    }
    Ok(name.to_string())
}

/// 머신 하나의 붐빔
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Busy {
    pub name: String,
    /// 연결돼 있고 점검 이상이 없다
    pub ready: bool,
    /// 모든 프로젝트의 열린(시작 중 포함) thread 수
    pub open: u32,
    pub load_x100: Option<u32>,
    /// 자동 배정 비중(사람이 정한 값, 없으면 CPU 수). 0이면 자동 배정에서 뺀다
    pub weight: u32,
}

/// 덜 붐비는 차례(고를 수 있는 머신만): 열린 thread÷비중이 작은 차례 → 부하 낮은 차례(모르면 뒤) → 이름. 비중 0은 뺀다
pub(crate) fn least_busy_order(mut all: Vec<Busy>) -> Vec<String> {
    all.retain(|b| b.ready && b.weight > 0);
    let key = |b: &Busy| (u64::from(b.open) * 1_000_000 / u64::from(b.weight), b.load_x100.unwrap_or(u32::MAX));
    all.sort_by(|a, b| (key(a), &a.name).cmp(&(key(b), &b.name)));
    all.into_iter().map(|b| b.name).collect()
}

impl Host {
    /// 머신마다 붐빔과 host 로컬 머신 이름
    fn busy(&self) -> (Vec<Busy>, Option<String>) {
        let mut open: HashMap<String, u32> = HashMap::new();
        for r in self.db.threads(None).unwrap_or_default().iter().filter_map(|j| {
            serde_json::from_str::<ThreadRec>(j)
                .inspect_err(|error| {
                    aaa_common::diagnostic::observe(error, "선택 자료를 읽지 못해 기존 fallback을 쓴다")
                })
                .ok()
        }) {
            if matches!(r.status, ThreadStatus::Open | ThreadStatus::Starting) {
                *open.entry(r.machine_id).or_default() += 1;
            }
        }
        let views = self.machine_views();
        let local = views.iter().find(|m| m.local).map(|m| m.name.clone());
        let all = views
            .into_iter()
            .map(|m| Busy {
                ready: m.connection == Connection::Connected && m.problems.is_empty(),
                open: open.get(&m.id).copied().unwrap_or(0),
                load_x100: m.health.as_ref().and_then(|h| h.load_x100),
                weight: m.weight.or_else(|| m.health.as_ref().map(|h| h.cpus)).unwrap_or(1),
                name: m.name,
            })
            .collect();
        (all, local)
    }

    /// 덜 붐비는 차례의 머신 이름과 host 로컬 머신 이름(「바로 시작」 미리보기)
    pub(crate) fn machine_order(&self) -> (Vec<String>, Option<String>) {
        let (all, local) = self.busy();
        (least_busy_order(all), local)
    }

    /// 머신별 Worker thread 자리 사용량과 유효 한도(`machine_id` → `(사용 중, 유효 한도)`).
    pub(crate) fn machine_slot_usage(&self) -> HashMap<String, (u32, Option<u32>)> {
        let slots = self.db.all_machine_worker_slots().unwrap_or_default();
        let limits = self.machine_max_threads_map();
        let ids: Vec<String> = self.inner.lock().unwrap().machines.keys().cloned().collect();
        ids.into_iter()
            .map(|mid| {
                let used = slots.get(&mid).copied().unwrap_or(0);
                let limit = limits.get(&mid).copied().unwrap_or_default().effective();
                (mid, (used, limit))
            })
            .collect()
    }

    /// 머신 이름별 Worker thread 자리 사용량과 유효 한도(`ThreadStartPreview`용).
    pub(crate) fn machine_slots_by_name(&self) -> std::collections::BTreeMap<String, aaa_proto::MachineSlotUsage> {
        let usage = self.machine_slot_usage();
        let i = self.inner.lock().unwrap();
        i.machines
            .iter()
            .map(|(mid, m)| {
                let (open, limit) =
                    usage.get(mid).copied().unwrap_or((0, aaa_proto::MachineThreadLimit::Default.effective()));
                (m.name.clone(), aaa_proto::MachineSlotUsage { open, limit })
            })
            .collect()
    }

    /// 자동 배정 차례: 덜 붐비는 차례에서 다른 일의 독점 예약·착지 중 머신을 뺀다. 뺀 까닭도 돌려준다.
    /// `task`는 시작할 할 일 ULID(예약 주인 할 일이면 그 머신에 들어간다)
    pub(crate) fn auto_machine_order(&self, project: &str, task: Option<&str>) -> (Vec<String>, Vec<String>) {
        let landing = self.landing_machines();
        let mut order = Vec::new();
        let mut blocked = Vec::new();
        for name in self.machine_order().0 {
            let Ok(mid) = self.resolve_machine(Some(&name)) else { continue };
            if let Some(why) = self.reservation_block(&mid, project, task) {
                blocked.push(why);
            } else if let Some(t) = landing.get(&mid) {
                blocked.push(format!("{name} 착지 중({t})"));
            } else {
                order.push(name);
            }
        }
        (order, blocked)
    }

    /// 일반 Worker 자동 배정 차례: `auto_machine_order`에서 머신 동시 thread 한도가 찬 머신도 뺀다.
    /// 돌려주는 값: `(자리 남은 머신 차례, 뺀 까닭 목록, 한도가 찬 머신 이름 차례)`
    pub(crate) fn auto_worker_machine_order(
        &self,
        project: &str,
        task: Option<&str>,
    ) -> (Vec<String>, Vec<String>, Vec<String>) {
        let (order, mut blocked) = self.auto_machine_order(project, task);
        let usage = self.machine_slot_usage();
        let mut available = Vec::new();
        let mut full = Vec::new();
        for name in order {
            let Ok(mid) = self.resolve_machine(Some(&name)) else { continue };
            let (used, limit) =
                usage.get(&mid).copied().unwrap_or((0, aaa_proto::MachineThreadLimit::Default.effective()));
            if let Some(cap) = limit
                && used >= cap
            {
                blocked.push(format!("{name} 한도 참({used}/{cap})"));
                full.push(name);
            } else {
                available.push(name);
            }
        }
        (available, blocked, full)
    }

    /// 칸에 쓸 값(`task_edit`의 저장소 판정)
    pub(crate) fn task_repo_ok(&self, project: &str, raw: &str) -> Result<String, String> {
        check_repo(&self.settings(project).repos, raw)
    }

    /// `--from-task` 시작에 task 저장소 칸을 옮긴다(`apply_from_task` 뒤). `kind_given`·`a.repo`·`a.machine`은 요청이 정한 값이다.
    /// 칸이 비면 요청의 `--repo`를 그 칸처럼 쓰고, 그것도 없으면 작업 폴더로 띄운다(요청이 `--kind`를 정하지 않았으면 경고).
    pub(crate) fn apply_task_repo(
        &self,
        a: &mut StartArgs,
        field: Option<&str>,
        kind_given: Option<ThreadKind>,
    ) -> Result<Option<String>, ErrorBody> {
        let repos = self.settings(&a.project).repos;
        let given = a.repo.clone();
        let want = match (field, given.as_deref()) {
            (Some(f), Some(g)) => {
                let g_name = check_repo(&repos, g).map_err(bad)?;
                if g_name != f {
                    return Err(bad(format!("task 저장소 칸과 --repo가 다르다: {f} / {g}")));
                }
                Some(f.to_string())
            }
            (Some(f), None) => Some(f.to_string()),
            // 칸이 빈 task에 project.toml에 없는 경로를 주면 지금처럼 그 경로로 띄운다(일반 `thread start --repo`와 같다)
            (None, Some(g)) => match check_repo(&repos, g) {
                Ok(name) => Some(name),
                Err(_) if g.contains(['/', '\\']) => {
                    return if a.machine.is_some() {
                        Ok(Some("project.toml에 없는 workspace다. 명시한 머신 지정을 따른다".into()))
                    } else {
                        Err(err(ErrorCode::Unavailable, "자리 대기: 등록되지 않은 workspace는 자동 배정하지 않는다"))
                    };
                }
                Err(e) => return Err(bad(e)),
            },
            (None, None) => None,
        };
        if let Some(name) = want.as_deref()
            && name != REPO_DIR
            && !repos.iter().any(|r| repo_name(&r.path) == Some(name))
        {
            return Err(bad(format!("project.toml repos에 {name} 저장소가 없다")));
        }
        let (all, local) = self.machine_order();
        // 지정한 머신의 예약·한도는 시작 직전·선점 트랜잭션이 판정한다.
        // 자동 배정은 일반 Worker일 때 한도가 찬 머신을 빼고, `--over-limit`·기획 대화는 한도를 무시한다.
        let respect_limit = a.over_limit.is_none() && a.design.is_none();
        let (mut order, blocked, full_machines) = if a.machine.is_some() {
            (all, Vec::new(), Vec::new())
        } else if respect_limit {
            self.auto_worker_machine_order(&a.project, a.start_task.as_ref().and_then(|t| t.id.as_deref()))
        } else {
            let (order, blocked) =
                self.auto_machine_order(&a.project, a.start_task.as_ref().and_then(|t| t.id.as_deref()));
            (order, blocked, Vec::new())
        };
        let blocked =
            if blocked.is_empty() { String::new() } else { format!(" · 뺀 머신: {}", blocked.join(", ")) };
        let workspace = want.as_deref().unwrap_or(REPO_DIR);
        let explicit = a.machine.is_some();
        let mut access_warning = None;
        let mut allowed_full = Vec::new();
        if let Some(machine) = &a.machine {
            if !self.workspace_allowed(&a.project, workspace, machine)? {
                access_warning =
                    Some(format!("{machine}의 {workspace} 자동 배정 허용은 꺼져 있다. 명시한 머신 지정을 따른다"));
            }
        } else {
            let mut allowed = Vec::new();
            for machine in order {
                if self.workspace_allowed(&a.project, workspace, &machine)? {
                    allowed.push(machine);
                }
            }
            for machine in &full_machines {
                if self.workspace_allowed(&a.project, workspace, machine)? {
                    allowed_full.push(machine.clone());
                }
            }
            order = allowed;
            if order.is_empty() {
                if !allowed_full.is_empty() {
                    return Err(err(
                        ErrorCode::Unavailable,
                        format!(
                            "start_wait: 머신 실행 한도 참({}){blocked}. `aaa task reserve`로 예약한다",
                            allowed_full.join(", ")
                        ),
                    ));
                }
                return Err(err(
                    ErrorCode::Unavailable,
                    format!(
                        "자리 대기: {workspace} 자동 배정이 허용된 연결 머신이 없다{blocked}. 기기 정보에서 workspace 허용을 켠다"
                    ),
                ));
            }
        }
        let mut warning = None;
        match want.as_deref() {
            None | Some(REPO_DIR) => {
                if kind_given == Some(ThreadKind::Worktree) {
                    return Err(bad("task가 작업 폴더인데 --kind worktree다"));
                }
                if want.is_none() && kind_given.is_none() {
                    warning = Some("task에 저장소 칸이 없어 작업 폴더로 띄웠다".to_string());
                }
                a.kind = ThreadKind::Dir;
                a.repo = None;
                if a.machine.is_none() {
                    a.machine = order.into_iter().next();
                }
            }
            Some(name) => {
                if kind_given == Some(ThreadKind::Dir) {
                    return Err(bad(format!("task 저장소가 {name}인데 --kind dir다")));
                }
                // 그 이름의 repos 줄(머신 이름, 경로). 요청이 경로를 줬으면 그 경로만(끝 구분자 무시, `check_repo`와 같다)
                let trim = |p: &str| p.trim_end_matches(['/', '\\']).to_string();
                let named: Vec<&Repo> = repos
                    .iter()
                    .filter(|r| repo_name(&r.path) == Some(name))
                    .filter(|r| given.as_deref().is_none_or(|g| !g.contains(['/', '\\']) || trim(&r.path) == trim(g)))
                    .collect();
                if named.is_empty() {
                    return Err(bad(format!("project.toml repos에 {name} 저장소가 없다")));
                }
                // 머신을 적지 않은 줄은 host 로컬 머신이다: 로컬 agent가 없으면 그 줄은 띄울 곳이 없다
                let mut cands: Vec<(String, String)> = named
                    .iter()
                    .filter_map(|r| Some((r.machine.clone().or_else(|| local.clone())?, r.path.clone())))
                    .collect();
                if cands.is_empty() {
                    return Err(err(
                        ErrorCode::NotFound,
                        format!("{name} 저장소가 host 로컬 머신에만 있는데 로컬 agent가 없다"),
                    ));
                }
                if !explicit {
                    let full_with_repo: Vec<String> = cands
                        .iter()
                        .filter(|(machine, _)| allowed_full.contains(machine))
                        .map(|(machine, _)| machine.clone())
                        .collect();
                    cands.retain(|(machine, _)| order.contains(machine));
                    if cands.is_empty() {
                        if !full_with_repo.is_empty() {
                            return Err(err(
                                ErrorCode::Unavailable,
                                format!(
                                    "start_wait: {name} 저장소 머신 실행 한도 참({}){blocked}. `aaa task reserve`로 예약한다",
                                    full_with_repo.join(", ")
                                ),
                            ));
                        }
                        return Err(err(
                            ErrorCode::Unavailable,
                            format!("자리 대기: {name} 저장소가 있고 자동 배정이 허용된 연결 머신이 없다{blocked}"),
                        ));
                    }
                }
                if let Some(m) = &a.machine {
                    cands.retain(|(cm, _)| cm == m);
                    if cands.is_empty() {
                        return Err(bad(format!("{m}에 {name} 저장소가 없다(project.toml repos)")));
                    }
                }
                let (machine, path) = if cands.len() == 1 {
                    cands.remove(0)
                } else {
                    let pick = order.iter().find_map(|o| cands.iter().position(|(cm, _)| cm == o));
                    match pick {
                        Some(i) => cands.remove(i),
                        None => {
                            let mut names: Vec<_> = cands.iter().map(|(m, _)| m.as_str()).collect();
                            names.dedup();
                            return Err(err(
                                ErrorCode::Unavailable,
                                format!(
                                    "{name} 저장소가 있는 머신({})이 모두 끊겼거나 점검 이상이다",
                                    names.join(", ")
                                ),
                            ));
                        }
                    }
                };
                // 고른 머신에 같은 이름 저장소가 또 있으면 말없이 고르지 않는다
                let same: Vec<&str> = cands.iter().filter(|(m, _)| *m == machine).map(|(_, p)| p.as_str()).collect();
                if !same.is_empty() {
                    return Err(bad(format!(
                        "{machine}에 {name} 저장소가 둘 이상이다({path}, {}). --repo로 경로를 준다",
                        same.join(", ")
                    )));
                }
                a.kind = ThreadKind::Worktree;
                a.repo = Some(path);
                a.machine = Some(machine);
            }
        }
        if !explicit {
            a.automatic_workspace = Some(workspace.into());
        }
        Ok(match (warning, access_warning) {
            (Some(a), Some(b)) => Some(format!("{a} · {b}")),
            (a, b) => a.or(b),
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn repo(path: &str, machine: Option<&str>) -> Repo {
        Repo { path: path.into(), machine: machine.map(Into::into) }
    }

    #[test]
    fn names_and_values() {
        let repos = [
            repo("/work/aaa", None),
            repo("/srv/b/aaa/", Some("mac-b")),
            repo(r"C:\src\rc", Some("win-a")),
            repo("/work/한글", None),
        ];
        assert_eq!(repo_names(&repos), ["aaa", "rc"], "겹침·칸에 못 쓰는 이름은 뺀다");
        assert_eq!(check_repo(&repos, "aaa").unwrap(), "aaa");
        assert_eq!(check_repo(&repos, "/srv/b/aaa").unwrap(), "aaa", "경로는 이름으로");
        assert_eq!(check_repo(&repos, r"C:\src\rc").unwrap(), "rc");
        assert_eq!(check_repo(&repos, REPO_DIR).unwrap(), REPO_DIR);
        assert!(check_repo(&repos, "bbb").unwrap_err().contains("있는 것: aaa, rc"));
        assert!(check_repo(&repos, "/work/bbb").unwrap_err().contains("없는 경로"));
        assert!(check_repo(&repos, "/work/한글").unwrap_err().contains("쓸 수 없는 이름"));
    }

    #[test]
    fn least_busy_skips_unready_then_open_load_name() {
        let b = |name: &str, ready, open, load| Busy { name: name.into(), ready, open, load_x100: load, weight: 8 };
        let order = least_busy_order(vec![
            b("mac-a", true, 2, Some(10)),
            b("mac-b", true, 1, None),
            b("mac-c", true, 1, Some(300)),
            b("mac-d", false, 0, Some(0)),
            b("mac-e", true, 1, Some(300)),
        ]);
        assert_eq!(order, ["mac-c", "mac-e", "mac-b", "mac-a"]);
    }

    /// 비중 계약: 열린 thread를 비중(기본 CPU 수)으로 나눈 몫이 작은 머신부터, 비중 0은 자동 배정에서 뺀다
    #[test]
    fn least_busy_divides_open_threads_by_weight_and_skips_zero() {
        let b = |name: &str, open, weight| Busy { name: name.into(), ready: true, open, load_x100: None, weight };
        // 24코어에 3개(0.125)가 8코어에 2개(0.25)보다 한가하다. 0은 비어 있어도 고르지 않는다
        let order = least_busy_order(vec![b("small", 2, 8), b("big", 3, 24), b("off", 0, 0)]);
        assert_eq!(order, ["big", "small"]);
    }
}
