//! profile 고르기와 실행 인자 풀기.

use super::*;

impl Host {
    pub(crate) fn profile_config(&self) -> Result<aaa_config::HostConfig, ErrorBody> {
        match self.config_dir.get() {
            Some(dir) => aaa_config::load_host(dir).map(|l| l.config).map_err(|e| bad(e.render())),
            None => Ok(self.cfg.clone()),
        }
    }

    pub(crate) async fn profiles(&self, machine: Option<&str>) -> Result<FrontResponse, ErrorBody> {
        let cfg = self.profile_config()?;
        let mid = match self.resolve_machine(machine) {
            Ok(mid) => Some(mid),
            Err(_) if machine.is_none() => None,
            Err(e) => return Err(e),
        };
        // agent에 묻는 것은 설치·로그인한 기본 harness뿐이다. 옛 agent의 사용자 정의는 쓰지 않는다.
        let detected = if let Some(mid) = &mid
            && self.machine_feature(mid, "host_profiles.v1")
            && let Ok(conn) = self.live_conn(mid)
        {
            match conn.request(AgentRequest::Harnesses).await? {
                AgentResponse::Profiles { profiles } => profiles,
                other => return Err(internal(format!("예상하지 못한 응답: {other:?}"))),
            }
        } else {
            Vec::new()
        };
        let mut profiles: Vec<aaa_proto::ProfileView> = cfg
            .profiles
            .iter()
            .map(|(name, p)| aaa_proto::ProfileView {
                name: name.clone(),
                harness: p.harness.clone(),
                model: (!p.model.is_empty()).then(|| p.model.clone()),
                effort: (!p.effort.is_empty()).then(|| p.effort.clone()),
                args: p.args.clone(),
                description: p.description.clone(),
                builtin: false,
            })
            .collect();
        profiles.extend(detected.into_iter().filter(|p| p.builtin && !cfg.profiles.contains_key(&p.name)));
        Ok(FrontResponse::Profiles {
            machine: mid.map(|mid| self.machine_name(&mid)).unwrap_or_else(|| "host".into()),
            profiles,
        })
    }

    pub(crate) fn profile_resolve(&self, name: Option<&str>) -> Result<FrontResponse, ErrorBody> {
        let cfg = self.profile_config()?;
        let name = name.unwrap_or_else(|| {
            if cfg.defaults.thread_profile.is_empty() { "claude" } else { &cfg.defaults.thread_profile }
        });
        let builtin = !cfg.profiles.contains_key(name);
        let p = cfg
            .profiles
            .get(name)
            .cloned()
            .or_else(|| aaa_config::profile_edit::builtin(name))
            .ok_or_else(|| bad(format!("host.toml에 profile `{name}`가 없다: `aaa profile list`로 본다")))?;
        Ok(FrontResponse::ProfileResolved {
            profile: aaa_proto::ProfileView {
                name: name.to_string(),
                harness: p.harness.clone(),
                model: (!p.model.is_empty()).then(|| p.model.clone()),
                effort: (!p.effort.is_empty()).then(|| p.effort.clone()),
                args: aaa_config::profile_edit::launch_flags(&p),
                description: p.description,
                builtin,
            },
        })
    }

    /// host에서 이름·기본값·safety를 풀어 전달한다. 옛 agent에는 정의를 잃은 채 이름만 보내지 않는다.
    pub(crate) fn resolved_profile(
        &self,
        project: Option<&str>,
        mid: &str,
        name: &str,
    ) -> Result<aaa_proto::ResolvedProfile, ErrorBody> {
        self.require_host_profiles(mid)?;
        let profile = self.configured_thread_profile(project, name)?;
        if profile.harness == "agy" {
            if project.is_none() {
                return Err(bad("agy는 자동 thread profile로 사용한다"));
            }
            if !self.machine_feature(mid, aaa_proto::AGY_WORKER_FEATURE) {
                return Err(bad("그 머신 agent는 agy 자동 thread를 지원하지 않는다"));
            }
            if !profile.args.is_empty() && !self.machine_feature(mid, aaa_proto::AGY_YOLO_FEATURE) {
                return Err(bad("그 머신 agent는 agy yolo를 지원하지 않는다. agent를 갱신한 뒤 시작한다"));
            }
            self.agy_subscription(mid)?;
        }
        Ok(profile)
    }

    /// 사람이 여는 새 pane(`PaneRun`). thread의 허용 목록·`thread_agent_args`는 닿지 않고, yolo가 켜진 곳에서 Codex만
    /// 권한 건너뛰기 인자를 더한다(plan §8.576). 값은 요청이 아니라 host 설정에서만 온다.
    pub(crate) fn resolved_pane_profile(&self, mid: &str, name: &str) -> Result<aaa_proto::ResolvedProfile, ErrorBody> {
        let mut profile = self.resolved_profile(None, mid, name)?;
        if profile.harness == "codex" && self.pane_yolo() {
            profile.args = aaa_config::safety::codex_pane_args(&profile.command, &profile.args);
        }
        Ok(profile)
    }

    /// 새 pane이 따르는 yolo: 이 host가 맡은 프로젝트의 실효값, 프로젝트가 아직 없으면 모든 프로젝트 기본값.
    /// 하나로 정할 수 없으면 권한을 넓히지 않는다.
    fn pane_yolo(&self) -> bool {
        match self.sole_project() {
            Ok(project) => self.safety_layers(project.as_deref()).0.resolve().yolo,
            Err(names) => {
                tracing::warn!(
                    projects = names.len(),
                    "맡은 프로젝트를 하나로 정하지 못해 새 pane에 yolo를 쓰지 않는다"
                );
                false
            }
        }
    }

    pub(super) fn agy_subscription(&self, mid: &str) -> Result<String, ErrorBody> {
        let i = self.inner.lock().unwrap();
        let m = i.machines.get(mid).filter(|m| m.conn.is_some()).ok_or_else(|| bad("agy 실행 머신이 끊겼다"))?;
        let mut subscriptions = m.features.iter().filter_map(|f| f.strip_prefix(aaa_proto::AGY_SUBSCRIPTION_PREFIX));
        let alias = subscriptions.next().filter(|alias| aaa_config::profile_edit::validate_name(alias).is_ok());
        match alias {
            Some(alias) if subscriptions.next().is_none() => Ok(alias.into()),
            _ => Err(bad("이 머신의 agy 개인 구독 별칭을 확인하지 못했다")),
        }
    }

    /// 승인 범위는 host 설정만 본다. 연결·agent 판은 실제 시작 후보를 고를 때 확인한다.
    pub(crate) fn configured_thread_profile(
        &self,
        project: Option<&str>,
        name: &str,
    ) -> Result<aaa_proto::ResolvedProfile, ErrorBody> {
        // 프로젝트가 없으면(새 pane) thread safety를 덧붙이지 않는다. 새 pane의 yolo는 `resolved_pane_profile`이 정한다.
        let safety = project.map(|project| {
            let s = self.safety(project);
            (self.default_thread_profile(project), s.thread_agent_args, s.yolo)
        });
        self.profile_definition(name, safety)
    }

    /// coordinator(`project open`, plan §8.180): safety의 coordinator 몫(참고 `Safety::launch_args`의 Role::Coordinator) —
    /// 프로젝트 기본 coordinator profile과 같은 harness의 기본 profile에 `coordinator_agent_args`, yolo면 권한 건너뛰기
    pub(crate) fn resolved_coordinator_profile(
        &self,
        project: &str,
        mid: &str,
        name: &str,
    ) -> Result<aaa_proto::ResolvedProfile, ErrorBody> {
        let s = self.safety(project);
        self.require_host_profiles(mid)?;
        let profile = self.profile_definition(
            name,
            Some((self.default_coordinator_profile(project), s.coordinator_agent_args, s.yolo)),
        )?;
        if profile.harness == "agy" {
            if !self.machine_feature(mid, aaa_proto::AGY_YOLO_FEATURE) {
                return Err(bad("그 머신 agent는 agy coordinator를 지원하지 않는다. agent를 갱신한 뒤 시작한다"));
            }
            self.agy_subscription(mid)?;
        }
        Ok(profile)
    }

    pub(super) fn require_host_profiles(&self, mid: &str) -> Result<(), ErrorBody> {
        if !self.machine_feature(mid, "host_profiles.v1") {
            return Err(bad(
                "그 머신 agent는 host profile을 받지 못한다(host_profiles.v1 없음). 연결은 유지된다. 그 머신 aaa agent를 갱신한 뒤 시작한다",
            ));
        }
        Ok(())
    }

    pub(super) fn profile_definition(
        &self,
        name: &str,
        safety: Option<(String, Vec<String>, bool)>,
    ) -> Result<aaa_proto::ResolvedProfile, ErrorBody> {
        let cfg = self.profile_config()?;
        let builtin = !cfg.profiles.contains_key(name);
        let mut p =
            cfg.profiles.get(name).cloned().or_else(|| aaa_config::profile_edit::builtin(name)).ok_or_else(|| {
                bad(format!(
                    "host.toml에 profile `{name}`가 없다: `aaa profile list`로 보고 사람이 `aaa profile add`로 더한다"
                ))
            })?;
        if let Some((default, agent_args, yolo)) = safety {
            if p.harness == "agy" {
                aaa_config::profile_edit::validate_agy_policy(&p, false).map_err(bad)?;
            }
            let legacy = cfg
                .profiles
                .get(&default)
                .cloned()
                .or_else(|| aaa_config::profile_edit::builtin(&default))
                .map(|p| p.harness)
                .unwrap_or_else(|| "claude".into());
            let mut args = aaa_config::safety::legacy_args(builtin, &p.harness, &agent_args, &legacy);
            args.extend(p.args);
            p.args = aaa_config::safety::apply_yolo(yolo, &p.harness, &args);
        }
        Ok(aaa_proto::ResolvedProfile {
            harness: p.harness,
            model: p.model,
            effort: p.effort,
            args: p.args,
            env: p.env,
            command: p.command,
        })
    }

    /// thread가 그 프로젝트에서 이 profile을 써도 되는가(safety `thread_profiles`, 참고 `check_allowed`). 목록은 사람만 바꾼다.
    pub(crate) fn check_profile_allowed(&self, project: &str, name: &str) -> Result<(), ErrorBody> {
        let safety = self.safety(project);
        if safety.profile_allowed(name) {
            return Ok(());
        }
        let list = safety.thread_profiles.unwrap_or_default();
        Err(err(
            ErrorCode::Forbidden,
            format!(
                "profile `{name}`는 `{project}`의 thread에 허용되지 않았다. 허용: {}. 이 목록은 사람만 바꾼다(`aaa profile allow threads … --project {project}`)",
                if list.is_empty() { "없음".to_string() } else { list.join(", ") }
            ),
        ))
    }

    /// `thread start`에 profile이 없을 때(참고 `resolve`·`new_project_default`): project.toml `thread_profile` → host.toml
    /// `[defaults] thread_profile` → 기본 profile `claude`. host.toml은 쓸 때마다 다시 읽는다.
    pub(crate) fn default_thread_profile(&self, project: &str) -> String {
        let own = self.settings(project).thread_profile;
        if !own.is_empty() {
            return own;
        }
        let global = match self.config_dir.get() {
            Some(dir) => aaa_config::safety::default_thread_profile(dir),
            None => self.cfg.defaults.thread_profile.clone(),
        };
        if global.is_empty() { "claude".into() } else { global }
    }

    /// `project open`에 profile이 없을 때(참고 `resolve`의 Role::Coordinator): project.toml `coordinator_profile` → host.toml
    /// `[defaults] coordinator_profile` → 기본 profile `claude`
    pub(crate) fn default_coordinator_profile(&self, project: &str) -> String {
        let own = self.settings(project).coordinator_profile;
        if !own.is_empty() {
            return own;
        }
        let global = match self.config_dir.get() {
            Some(dir) => aaa_config::safety::default_profile(dir, "coordinator_profile"),
            None => self.cfg.defaults.coordinator_profile.clone(),
        };
        if global.is_empty() { "claude".into() } else { global }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use aaa_proto::{DeviceRole, FrontRequest};

    struct Root(PathBuf);
    impl Drop for Root {
        fn drop(&mut self) {
            let _ = std::fs::remove_dir_all(&self.0);
        }
    }

    fn host(toml: &str) -> (Arc<Host>, Root) {
        let root = std::env::temp_dir().join(format!("aaa-pane-profile-{}", aaa_common::util::new_id()));
        std::fs::create_dir_all(root.join("c")).unwrap();
        std::fs::write(root.join("c/host.toml"), toml).unwrap();
        let mut cfg = aaa_config::HostConfig::default();
        cfg.projects.root = root.join("projects").to_string_lossy().into();
        cfg.notify.web_push = false;
        let h = Host::open(cfg, root.join("host")).unwrap();
        h.config_dir.set(root.join("c")).unwrap();
        (h, Root(root))
    }

    /// 프로젝트가 있으면 그 실효값(default를 덮는다), 없으면 모든 프로젝트 기본값, 하나로 정할 수 없으면 꺼짐
    #[tokio::test]
    async fn pane_yolo_follows_the_one_project_then_the_default() {
        for (toml, project, bare) in [
            ("", false, false),
            ("[safety.demo]\nyolo = true\n", true, false),
            ("[safety.default]\nyolo = true\n", true, true),
            ("[safety.default]\nyolo = true\n[safety.demo]\nyolo = false\n", false, true),
            ("[safety.other]\nyolo = true\n", false, false),
        ] {
            let (h, _root) = host(toml);
            assert_eq!(h.pane_yolo(), bare, "프로젝트 없음: {toml}");
            h.project_create("demo", Default::default(), "local:cli").unwrap();
            assert_eq!(h.pane_yolo(), project, "demo: {toml}");
        }
        let (h, root) = host("[safety.default]\nyolo = true\n");
        h.project_create("demo", Default::default(), "local:cli").unwrap();
        let folder = |name: &str| root.0.join("projects").join(name);
        std::fs::create_dir_all(folder("second")).unwrap();
        for entry in std::fs::read_dir(folder("demo")).unwrap().flatten().filter(|e| e.path().is_file()) {
            std::fs::copy(entry.path(), folder("second").join(entry.file_name())).unwrap();
        }
        assert!(h.sole_project().is_err(), "프로젝트 둘");
        assert!(!h.pane_yolo());
    }

    /// 보기 기기와 thread·평가자 안 CLI, 떼어 낸 프로세스는 yolo가 켜져 있어도 새 pane을 열지 못한다
    #[tokio::test]
    async fn readers_cannot_open_a_pane_that_skips_permissions() {
        let (h, _root) = host("[safety.default]\nyolo = true\n");
        for actor in ["device:viewer", "worker:p1", "evaluator:p1", "detached:1"] {
            let run = FrontRequest::PaneRun {
                machine: None,
                name: None,
                argv: vec![],
                cwd: None,
                cols: None,
                rows: None,
                profile: Some("codex".into()),
            };
            let e = h.call(DeviceRole::Reader, actor, run).await.unwrap_err();
            assert_eq!(e.code, ErrorCode::Forbidden, "{actor}: {}", e.message);
        }
    }
}
