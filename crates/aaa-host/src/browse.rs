//! 파일 화면(FRONT_API 1.218, t-3706): 저장소 main·thread 작업 폴더·project 폴더를 보기만 한다.
//!
//! host가 자리(`FilePlace`)를 머신과 뿌리로 바꾸어 그 머신 agent(`browse.v1`)에 묻는다. 웹은 폴더 경로를 직접 줄 수 없다.
//! 소스를 보이므로 조작 기기만이다(`needs_control`). 파일 내용은 파일 보기와 같은 30분 읽기 경로(`/f/<cap>`)로 읽는다.

use std::time::Duration;

use aaa_proto::{
    AgentRequest, AgentResponse, BROWSE_FEATURE, BrowseRepo, BrowseRoot, ErrorBody, ErrorCode, FilePlace, FrontRequest,
    FrontResponse,
};

use crate::files::FileSource;
use crate::{AgentConn, Host, err};

/// 저장소 맨 위를 읽을 때는 origin 받기(30초)가 낀다
const WAIT: Duration = Duration::from_secs(60);

impl Host {
    pub(crate) async fn call_browse(&self, actor: &str, req: FrontRequest) -> Result<FrontResponse, ErrorBody> {
        match req {
            FrontRequest::FilesPlaces { project } => {
                let repos = self
                    .design_targets(&project)?
                    .into_iter()
                    .map(|t| {
                        let machine = match self.resolve_machine(t.machine.as_deref()) {
                            Ok(mid) => self.machine_name(&mid),
                            Err(_) => t.machine.unwrap_or_default(),
                        };
                        BrowseRepo { repo: t.name, machine }
                    })
                    .collect();
                Ok(FrontResponse::FilesPlaces { project, repos })
            }
            FrontRequest::FilesDir { project, place, path, ignored } => {
                let (_, conn, root) = self.browse_root(&project, &place)?;
                match conn.request_timeout(AgentRequest::BrowseDir { root, path, ignored }, WAIT).await? {
                    AgentResponse::BrowseListed(listing) => Ok(FrontResponse::FilesDir { listing }),
                    _ => Err(err(ErrorCode::Internal, "예상하지 못한 응답")),
                }
            }
            FrontRequest::FilesFind { project, place, query } => {
                let (_, conn, root) = self.browse_root(&project, &place)?;
                match conn.request_timeout(AgentRequest::BrowseFind { root, query }, WAIT).await? {
                    AgentResponse::BrowseFound { paths, truncated } => {
                        Ok(FrontResponse::FilesFound { paths, truncated })
                    }
                    _ => Err(err(ErrorCode::Internal, "예상하지 못한 응답")),
                }
            }
            FrontRequest::FilesOpen { project, place, path } => {
                let (mid, conn, root) = self.browse_root(&project, &place)?;
                let ask = AgentRequest::BrowseOpen { root: root.clone(), path: path.clone() };
                let AgentResponse::BrowseOpened(file) = conn.request_timeout(ask, WAIT).await? else {
                    return Err(err(ErrorCode::Internal, "예상하지 못한 응답"));
                };
                self.db.audit(actor, "files_open", &format!("{project} {} {} bytes", file.info.path, file.info.size));
                if file.secret || file.outside {
                    return Ok(FrontResponse::FilesOpen { file, url: None });
                }
                let source = match (root, &file.commit) {
                    (BrowseRoot::Tree { repo }, Some(commit)) => {
                        FileSource::Tree { repo, commit: commit.clone(), path: file.info.path.clone() }
                    }
                    (BrowseRoot::Dir { .. }, _) => FileSource::Disk(file.info.path.clone()),
                    _ => return Err(err(ErrorCode::Internal, "읽은 판을 모른다")),
                };
                let url = Some(self.file_url(mid, source, &file.info));
                Ok(FrontResponse::FilesOpen { file, url })
            }
            _ => Err(err(ErrorCode::Internal, "파일 화면 요청이 아니다")),
        }
    }

    /// 자리의 머신·연결·뿌리
    fn browse_root(&self, project: &str, place: &FilePlace) -> Result<(String, AgentConn, BrowseRoot), ErrorBody> {
        let (mid, root) = match place {
            FilePlace::Main { repo } => {
                let target = self
                    .design_targets(project)?
                    .into_iter()
                    .find(|t| &t.name == repo)
                    .ok_or_else(|| err(ErrorCode::NotFound, format!("프로젝트 저장소가 아니다: {repo}")))?;
                (self.resolve_machine(target.machine.as_deref())?, BrowseRoot::Tree { repo: target.path })
            }
            FilePlace::Thread { thread } => {
                let rec = self.load(project, thread)?;
                let dir = rec.cwd.clone().ok_or_else(|| err(ErrorCode::NotFound, "thread 작업 폴더 기록이 없다"))?;
                (rec.machine_id.clone(), BrowseRoot::Dir { dir })
            }
            FilePlace::Project => {
                let dir = self.project_dir(project)?.to_string_lossy().into_owned();
                (self.resolve_machine(None)?, BrowseRoot::Dir { dir })
            }
        };
        let conn = self.live_conn(&mid)?;
        if !self.machine_feature(&mid, BROWSE_FEATURE) {
            return Err(err(
                ErrorCode::Unavailable,
                "그 머신 agent가 파일 화면을 아직 모른다(agent binary를 바꿔야 한다)",
            ));
        }
        Ok((mid, conn, root))
    }
}
