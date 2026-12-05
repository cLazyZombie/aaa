//! 머신별 마지막 배포 보존 근거를 모아 등록 산출물의 정리를 맡긴다.
use std::sync::Arc;

use aaa_proto::{AgentRequest, AgentResponse, DEPLOY_ARTIFACT_FEATURE, DeployArtifactPins, ErrorBody};

use crate::{Host, orch::internal};

const DAY_MS: u64 = 24 * 60 * 60 * 1000;

#[derive(serde::Serialize, serde::Deserialize)]
struct Inventory {
    checked_at_ms: u64,
    running_sha256: Option<String>,
    pins: DeployArtifactPins,
}

fn merge(pins: &mut DeployArtifactPins, other: DeployArtifactPins) {
    pins.complete &= other.complete;
    pins.sha256.extend(other.sha256);
    pins.versions.extend(other.versions);
}

impl Host {
    pub(crate) fn deploy_artifact_pass(self: &Arc<Self>) {
        let now = aaa_common::util::now_ms();
        let key = "deploy-artifacts:checked";
        let due =
            (|| -> Result<bool, ErrorBody> {
                if self.rollout_busy()?
                    || !self.inner.lock().unwrap().machines.values().any(|m| {
                        !m.dev_mode && m.conn.is_some() && m.features.iter().any(|f| f == DEPLOY_ARTIFACT_FEATURE)
                    })
                {
                    return Ok(false);
                }
                let last = self.db.meta(key).map_err(internal)?.and_then(|s| s.parse::<u64>().ok());
                if last.is_some_and(|ms| now.saturating_sub(ms) < DAY_MS) {
                    return Ok(false);
                }
                self.db.set_meta(key, &now.to_string()).map_err(internal)?;
                Ok(true)
            })();
        match due {
            Ok(true) => {
                let host = self.clone();
                tokio::spawn(async move {
                    if let Err(e) = host.sweep_deploy_artifacts().await {
                        tracing::warn!(error = %e.message, "배포 산출물 정리 보류");
                    }
                });
            }
            Ok(false) => {}
            Err(e) => tracing::warn!(error = %e.message, "배포 산출물 점검 일정 기록 실패"),
        }
    }

    async fn sweep_deploy_artifacts(&self) -> Result<(), ErrorBody> {
        let _gate = self.deploy_artifact_gate.write().await;
        if self.rollout_busy()? {
            return Ok(());
        }
        let machines: Vec<_> = self
            .inner
            .lock()
            .unwrap()
            .machines
            .iter()
            .filter(|(_, m)| !m.dev_mode)
            .map(|(mid, m)| {
                (
                    mid.clone(),
                    m.conn.clone(),
                    m.features.iter().any(|f| f == DEPLOY_ARTIFACT_FEATURE),
                    m.build.sha256.clone(),
                    m.build.software.clone(),
                )
            })
            .collect();
        let mut pins = DeployArtifactPins { complete: true, ..Default::default() };
        pins.sha256.push(self.running_sha256.clone());
        let rollouts: Vec<_> = self
            .db
            .meta_suffixes("rollout:")
            .map_err(internal)?
            .into_iter()
            .filter(|id| id.len() == 26)
            .map(|id| self.load_rollout(&id))
            .collect::<Result<_, _>>()?;
        for rollout in &rollouts {
            if rollout.state == aaa_proto::RolloutState::Done {
                pins.deployed.push(rollout.spec.sha256.clone());
                pins.deployed.extend(rollout.spec.artifacts.iter().map(|item| item.sha256.clone()));
            }
        }
        let mut individual = std::collections::BTreeMap::<String, u64>::new();
        for id in self.db.meta_suffixes("deploy:").map_err(internal)? {
            if let Some(raw) = self.db.meta(&format!("deploy:{id}")).map_err(internal)? {
                let record: serde_json::Value = serde_json::from_str(&raw).map_err(internal)?;
                if let (Some(mid), Some(at)) = (
                    record["machine"].as_str(),
                    record["last_requested_ms"].as_u64().or_else(|| record["created_ms"].as_u64()),
                ) {
                    let seen = individual.entry(mid.into()).or_default();
                    *seen = (*seen).max(at);
                }
            }
        }
        let mut targets = Vec::new();
        for (mid, conn, capable, sha256, software) in machines {
            pins.sha256.extend(sha256.clone());
            if let Some((_, version)) = software.as_deref().and_then(|s| s.rsplit_once('+'))
                && version.len() == 12
                && version.bytes().all(|b| b.is_ascii_hexdigit())
            {
                pins.versions.push(version.to_ascii_lowercase());
            }
            let key = format!("deploy-artifacts:pins:{mid}");
            match conn {
                Some(conn) if capable => match conn.request(AgentRequest::DeployArtifactInventory).await {
                    Ok(AgentResponse::DeployArtifactInventory(snapshot)) => {
                        let inventory = Inventory {
                            checked_at_ms: aaa_common::util::now_ms(),
                            running_sha256: sha256,
                            pins: snapshot,
                        };
                        self.db
                            .set_meta(&key, &serde_json::to_string(&inventory).map_err(internal)?)
                            .map_err(internal)?;
                        merge(&mut pins, inventory.pins);
                        targets.push((mid, conn));
                    }
                    Ok(_) => pins.complete = false,
                    Err(e) => {
                        pins.complete = false;
                        tracing::warn!(machine = %mid, error = %e.message, "배포판 보존 목록 미확인");
                    }
                },
                None => match self.db.meta(&key).map_err(internal)? {
                    Some(snapshot) => {
                        let inventory: Inventory = serde_json::from_str(&snapshot).map_err(internal)?;
                        // 오프라인 기록 이후 배포나 실행 판 변경이 있으면 오래된 보호 목록으로 삭제하지 않는다.
                        pins.complete &= inventory.running_sha256 == sha256
                            && individual.get(&mid).is_none_or(|at| *at < inventory.checked_at_ms)
                            && !rollouts.iter().any(|rollout| {
                                rollout.updated_ms >= inventory.checked_at_ms && rollout.spec.machines.contains(&mid)
                            });
                        merge(&mut pins, inventory.pins);
                    }
                    None => pins.complete = false,
                },
                Some(_) => pins.complete = false,
            }
        }
        pins.sha256.sort_unstable();
        pins.sha256.dedup();
        pins.versions.sort_unstable();
        pins.versions.dedup();
        pins.deployed.retain(|hash| hash.len() == 64);
        pins.deployed.sort_unstable();
        pins.deployed.dedup();
        for (mid, conn) in targets {
            if self.rollout_busy()? || self.live_conn(&mid)?.generation != conn.generation {
                return Ok(());
            }
            match conn.request(AgentRequest::DeployArtifactSweep(pins.clone())).await {
                Ok(AgentResponse::DeployArtifactsSwept { removed, remaining }) => {
                    let key = format!("deploy-artifacts:remaining:{mid}");
                    self.db.set_meta(&key, &serde_json::to_string(&remaining).map_err(internal)?).map_err(internal)?;
                    if removed > 0 {
                        tracing::info!(machine = %mid, removed, "배포 산출물 회수");
                    }
                }
                Ok(_) => tracing::warn!(machine = %mid, "배포 산출물 정리 응답 미확인"),
                Err(e) => tracing::warn!(machine = %mid, error = %e.message, "배포 산출물 정리 보류"),
            }
        }
        Ok(())
    }
}
