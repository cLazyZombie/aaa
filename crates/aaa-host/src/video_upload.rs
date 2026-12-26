//! 사용자가 올리는 영상(t-3539). 채팅·터미널·답 칸·할 일이 함께 쓴다. 그림은 요청 하나로 가는 기존 길(`attach`·`task_attach`)이다.
//!
//! - 브라우저가 조각(`CHUNK`)을 차례로 올리고 host는 받은 위치를 답한다. 끊기면 그 위치를 물어 이어 간다. 이미 받은 조각을 다시
//!   보내도 받은 위치만 답한다. 조각만 메모리에 두고 상태 폴더 `video-uploads/<ID>`에 쓴다.
//! - 다 받으면 프로젝트 `uploads/`(할 일·답·coordinator 대화)나 대상 머신의 세션 첨부 폴더로 옮긴다. 세션 폴더로는 그림과 같은
//!   `AttachWrite` 조각으로 보내 그 사이 화면 출력이 끼어든다. `attach_video.v1`을 모르는 agent면 올리기 전에 거부한다.
//! - 옮기기는 요청과 따로 돈다. 웹은 `finish`를 거듭 불러 진행을 읽는다(한 번에 최대 `WAIT`).
//! - 올리다 만 파일은 하루 뒤 다음 올리기 때 지운다. 상태는 메모리에 있어 host가 다시 뜨면 웹이 처음부터 올린다.

use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::time::Duration;

use aaa_common::util::{now_ms, sha256_file, video_extension};
use aaa_proto::{
    ATTACH_VIDEO_FEATURE, AgentRequest, AgentResponse, B64, DeviceRole, ErrorBody, ErrorCode, VIDEO_KEEP_DAYS,
    VIDEO_MAX_BYTES,
};
use serde::{Deserialize, Serialize};
use tokio::sync::watch;

use crate::orch::internal;
use crate::{Host, err};

/// 브라우저가 한 번에 올리는 조각
pub(crate) const CHUNK: usize = 1 << 20;
/// 옮기기 진행을 한 요청이 기다리는 한도
const WAIT: Duration = Duration::from_secs(1);
const STALE_MS: u64 = 24 * 3600 * 1000;
/// 함께 받는 올리기 수
const MAX_ACTIVE: usize = 16;
/// 자리가 다 찼을 때 버려진 것으로 보는 때. 웹은 10분 동안 나아가지 못하면 그만둔다
const IDLE_MS: u64 = 15 * 60 * 1000;
/// 영상 머리에서 형식을 정하는 데 드는 첫 조각의 길이
const HEAD: usize = 64;

#[derive(Debug, Clone, Deserialize)]
pub(crate) struct Create {
    /// 이 pane에 붙인다. `project`와 하나만 준다
    #[serde(default)]
    pub pane: Option<String>,
    #[serde(default)]
    pub project: Option<String>,
    /// 다 옮긴 뒤 pane에 따옴표 경로를 넣는다(터미널 보기)
    #[serde(default)]
    pub insert: bool,
    pub size: u64,
}

#[derive(Clone)]
enum Target {
    /// 프로젝트 uploads/. 경로를 `uploads/<이름>`으로 답한다
    Project(String),
    /// coordinator pane: 프로젝트 uploads/의 절대 경로
    Coordinator {
        project: String,
        pane: String,
        machine: String,
    },
    Pane {
        pane: String,
        machine: String,
    },
}

#[derive(Debug, Clone, Serialize, PartialEq, Eq)]
#[serde(tag = "state", rename_all = "snake_case")]
pub(crate) enum Stage {
    Receiving,
    Moving {
        moved: u64,
    },
    Done {
        path: String,
        inserted: bool,
        note: Option<String>,
    },
    /// `retry`면 받은 파일을 두었다: `finish`를 다시 부르면 옮기기만 다시 한다
    Failed {
        message: String,
        retry: bool,
    },
}

impl Stage {
    /// 상태 폴더의 받은 파일을 쥐고 있다
    fn holds_file(&self) -> bool {
        !matches!(self, Stage::Done { .. } | Stage::Failed { retry: false, .. })
    }
}

#[derive(Debug, Serialize)]
pub(crate) struct View {
    pub id: String,
    pub chunk: usize,
    pub size: u64,
    pub received: u64,
    #[serde(flatten)]
    pub stage: Stage,
}

pub(crate) struct Upload {
    id: String,
    device: String,
    target: Target,
    insert: bool,
    size: u64,
    file: PathBuf,
    /// 받은 길이. 쓰는 동안 잡아 같은 올리기의 조각을 차례로 쓴다
    received: tokio::sync::Mutex<u64>,
    stage: watch::Sender<Stage>,
    started: AtomicBool,
    cancelled: AtomicBool,
    touched_ms: AtomicU64,
}

impl Upload {
    pub(crate) fn id(&self) -> &str {
        &self.id
    }

    async fn view(&self) -> View {
        let received = *self.received.lock().await;
        View { id: self.id.clone(), chunk: CHUNK, size: self.size, received, stage: self.stage.borrow().clone() }
    }

    /// 받은 위치와 맞는 조각만 쓴다
    async fn put(&self, offset: u64, bytes: axum::body::Bytes) -> Result<(), ErrorBody> {
        let mut received = self.received.lock().await;
        if self.cancelled.load(Ordering::Relaxed) {
            return Err(cancelled());
        }
        if offset != *received || bytes.is_empty() {
            return Ok(());
        }
        let end = offset + bytes.len() as u64;
        if end > self.size {
            return Err(err(ErrorCode::BadRequest, "조각이 전체 길이를 넘는다"));
        }
        if offset == 0 && video_extension(&bytes[..bytes.len().min(HEAD)]).is_none() {
            return Err(err(ErrorCode::BadRequest, "MP4·MOV·WebM 영상만 올린다"));
        }
        let path = self.file.clone();
        tokio::task::spawn_blocking(move || write_at(&path, offset, &bytes))
            .await
            .map_err(internal)?
            .map_err(internal)?;
        *received = end;
        Ok(())
    }
}

fn gone() -> ErrorBody {
    err(ErrorCode::NotFound, "올리던 영상 기록이 없다. 처음부터 올린다")
}
fn cancelled() -> ErrorBody {
    err(ErrorCode::BadRequest, "올리기를 취소했다")
}
fn drop_file(path: &Path) {
    aaa_common::diagnostic::ignored(std::fs::remove_file(path), "정리 실패가 본 작업의 결과를 덮지 않게 한다");
}

/// 끝난 할 일(`- [x]`)과 그 메모를 뺀 글. 할 일 줄은 목록 파서와 같은 눈으로 본다. 끝난 일 아래의 열린 하위 일과,
/// 어느 할 일의 메모도 아닌 들여쓰지 않은 줄은 남긴다
fn open_task_text(tasks: &str) -> String {
    let mut done = false;
    let mut out = String::new();
    for line in tasks.lines().filter(|l| !l.trim().is_empty()) {
        let text = line.trim_start();
        let task = crate::tasks::is_task(line);
        let closed = task && matches!(text.get(3..4), Some("x" | "X"));
        if crate::tasks::indent(line) == 0 {
            done = closed;
        } else if task && !closed {
            done = false;
        }
        if !done {
            out.push_str(line);
            out.push('\n');
        }
    }
    out
}

/// 옮기다 host가 꺼져 `uploads/`에 남은 임시 파일(`.<올리기 ID>.part`)
fn stale_staged(project: &Path, now: std::time::SystemTime) -> Vec<PathBuf> {
    let dir = project.join("uploads");
    if !dir.symlink_metadata().is_ok_and(|m| m.is_dir()) {
        return Vec::new();
    }
    let ours = |name: &str| {
        name.strip_prefix('.')
            .and_then(|n| n.strip_suffix(".part"))
            .is_some_and(|id| id.len() == 32 && id.bytes().all(|b| matches!(b, b'0'..=b'9' | b'a'..=b'f')))
    };
    let old = |path: &PathBuf| {
        path.symlink_metadata().is_ok_and(|m| {
            m.is_file()
                && m.modified()
                    .is_ok_and(|at| now.duration_since(at).is_ok_and(|age| age > Duration::from_millis(STALE_MS)))
        })
    };
    let entries = std::fs::read_dir(&dir).into_iter().flatten().flatten();
    entries.filter(|e| e.file_name().to_str().is_some_and(ours)).map(|e| e.path()).filter(old).collect()
}

/// 프로젝트 `uploads/`에서 `VIDEO_KEEP_DAYS`가 지나 지울 영상의 이름. 올리기가 만든 이름(`<16 hex>.<확장자>`)의
/// 일반 파일만 고른다: 링크·폴더·사용자가 직접 넣은 이름·그림·문서와, 끝나지 않은 할 일이 가리키는 영상은 남긴다.
/// `uploads/`가 링크면 폴더 밖이므로 보지 않고, 할 일을 읽지 못하면 무엇이 쓰이는지 모르므로 지우지 않는다
fn expired_videos(project: &Path, now: std::time::SystemTime) -> Vec<String> {
    let keep = Duration::from_secs(VIDEO_KEEP_DAYS * 24 * 3600);
    let dir = project.join("uploads");
    if !dir.symlink_metadata().is_ok_and(|m| m.is_dir()) {
        return Vec::new();
    }
    let old = |path: &Path| {
        path.symlink_metadata().is_ok_and(|m| {
            m.is_file() && m.modified().is_ok_and(|at| now.duration_since(at).is_ok_and(|age| age > keep))
        })
    };
    let mut names: Vec<String> = std::fs::read_dir(&dir)
        .into_iter()
        .flatten()
        .flatten()
        .filter_map(|e| e.file_name().into_string().ok())
        .filter(|name| crate::task_attach::valid_name(name) && aaa_common::util::is_video_name(name))
        .filter(|name| old(&dir.join(name)))
        .collect();
    if names.is_empty() {
        return names;
    }
    let Ok(tasks) = std::fs::read_to_string(project.join("TASKS.md")) else { return Vec::new() };
    let open = open_task_text(&tasks);
    names.retain(|name| !open.contains(name.as_str()));
    names
}

/// 조각 하나를 `offset`에 쓴다. 앞선 쓰기가 도중에 실패해 남은 꼬리는 잘라 낸다
fn write_at(path: &Path, offset: u64, bytes: &[u8]) -> std::io::Result<()> {
    use std::io::{Seek, SeekFrom, Write};
    let mut file = if offset == 0 && !path.exists() {
        aaa_common::private_file::new_file(path)?
    } else {
        std::fs::OpenOptions::new().write(true).open(path)?
    };
    file.set_len(offset)?;
    file.seek(SeekFrom::Start(offset))?;
    file.write_all(bytes)
}

impl Host {
    fn videos_dir(&self) -> PathBuf {
        self.state.join("video-uploads")
    }

    /// 하루 넘게 손대지 않은 올리기와, 다시 뜨기 전 host가 남긴 파일을 지운다
    fn sweep_videos(&self) {
        let now = now_ms();
        let mut uploads = self.video_uploads.lock().unwrap();
        uploads.retain(|_, u| {
            let moving = matches!(*u.stage.borrow(), Stage::Moving { .. });
            moving || u.touched_ms.load(Ordering::Relaxed).saturating_add(STALE_MS) > now
        });
        for entry in std::fs::read_dir(self.videos_dir()).into_iter().flatten().flatten() {
            if !entry.file_name().to_str().is_some_and(|name| uploads.contains_key(name)) {
                drop_file(&entry.path());
            }
        }
    }

    /// 프로젝트마다 보관 기간이 지난 영상을 지운다. 새 영상을 올릴 때 돈다: 올리지 않으면 늘지도 않는다
    fn sweep_old_videos(&self) {
        for project in self.projects_all() {
            let (dir, now) = (Path::new(&project.path), std::time::SystemTime::now());
            for path in stale_staged(dir, now) {
                drop_file(&path);
            }
            if expired_videos(dir, now).is_empty() {
                continue;
            }
            let Ok(_writing) = self.files_writing() else { return };
            // 잠금을 기다리는 사이 다시 올렸을 수 있으므로 다시 본다
            for name in expired_videos(dir, now) {
                drop_file(&dir.join("uploads").join(&name));
                tracing::info!(project = %project.name, %name, "보관 기간이 지난 영상 정리");
            }
        }
    }

    pub(crate) fn video_create(&self, role: DeviceRole, device: &str, body: Create) -> Result<Arc<Upload>, ErrorBody> {
        if !role.can_control() {
            return Err(err(ErrorCode::Forbidden, "보기 권한으로는 올릴 수 없다"));
        }
        if body.size == 0 || body.size > VIDEO_MAX_BYTES {
            return Err(err(ErrorCode::TooLarge, format!("영상은 {}MiB까지 올린다", VIDEO_MAX_BYTES >> 20)));
        }
        let target = match (body.pane, body.project) {
            (Some(pane), None) => {
                let (pane, machine) = self.resolve_pane(&pane)?;
                self.check_running(&pane)?;
                let project = self
                    .projects_all()
                    .into_iter()
                    .find(|p| self.coordinator_panes(Path::new(&p.path)).iter().any(|p| p.id == pane));
                match project {
                    Some(p) => Target::Coordinator { project: p.name, pane, machine },
                    None => {
                        self.live_conn(&machine)?;
                        self.video_ready(&machine)?;
                        Target::Pane { pane, machine }
                    }
                }
            }
            (None, Some(project)) => {
                self.project_dir(&project)?;
                Target::Project(project)
            }
            _ => return Err(err(ErrorCode::BadRequest, "올릴 곳(pane·project)을 하나만 준다")),
        };
        self.sweep_videos();
        self.sweep_old_videos();
        aaa_common::util::ensure_private_dir(&self.videos_dir()).map_err(internal)?;
        let id = hex::encode(rand::random::<[u8; 16]>());
        let upload = Arc::new(Upload {
            id: id.clone(),
            device: device.to_string(),
            target,
            insert: body.insert,
            size: body.size,
            file: self.videos_dir().join(&id),
            received: tokio::sync::Mutex::new(0),
            stage: watch::Sender::new(Stage::Receiving),
            started: AtomicBool::new(false),
            cancelled: AtomicBool::new(false),
            touched_ms: AtomicU64::new(now_ms()),
        });
        let mut uploads = self.video_uploads.lock().unwrap();
        let active = |u: &&Arc<Upload>| u.stage.borrow().holds_file();
        if uploads.values().filter(active).count() >= MAX_ACTIVE {
            let now = now_ms();
            uploads.retain(|_, u| {
                let idle = u.touched_ms.load(Ordering::Relaxed).saturating_add(IDLE_MS) < now;
                let keep = !(idle && !matches!(*u.stage.borrow(), Stage::Moving { .. }));
                if !keep && u.stage.borrow().holds_file() {
                    drop_file(&u.file);
                }
                keep
            });
        }
        if uploads.values().filter(active).count() >= MAX_ACTIVE {
            return Err(err(ErrorCode::BadRequest, "올리는 영상이 너무 많다. 끝난 뒤 다시 올린다"));
        }
        uploads.insert(id, upload.clone());
        Ok(upload)
    }

    /// 그 머신 agent가 영상 첨부를 받는가
    pub(crate) fn video_ready(&self, machine: &str) -> Result<(), ErrorBody> {
        if self.machine_feature(machine, ATTACH_VIDEO_FEATURE) {
            return Ok(());
        }
        Err(err(
            ErrorCode::Unavailable,
            format!("{}의 aaa가 영상을 아직 받지 못한다. 그 머신 aaa를 갱신한다", self.machine_name(machine)),
        ))
    }

    fn video_of(&self, device: &str, id: &str) -> Result<Arc<Upload>, ErrorBody> {
        let upload = self.video_uploads.lock().unwrap().get(id).cloned().ok_or_else(gone)?;
        if upload.device != device {
            return Err(gone());
        }
        upload.touched_ms.store(now_ms(), Ordering::Relaxed);
        Ok(upload)
    }

    pub(crate) async fn video_view(&self, device: &str, id: &str) -> Result<View, ErrorBody> {
        Ok(self.video_of(device, id)?.view().await)
    }

    /// 조각 하나. 위치가 맞지 않으면 쓰지 않고 받은 위치를 답한다(웹이 거기서 잇는다)
    pub(crate) async fn video_put(
        &self,
        device: &str,
        id: &str,
        offset: u64,
        bytes: axum::body::Bytes,
    ) -> Result<View, ErrorBody> {
        let upload = self.video_of(device, id)?;
        // 따로 돈다: 연결이 끊겨 이 요청이 버려져도 쓰기가 끝날 때까지 잠금을 쥔다. 놓으면 늦은 쓰기가 이어 받은 조각을 잘라 낸다
        tokio::spawn(async move {
            upload.put(offset, bytes).await?;
            Ok(upload.view().await)
        })
        .await
        .map_err(internal)?
    }

    /// 다 받은 영상을 옮긴다. 이미 옮기는 중이면 진행을 기다렸다 답한다
    pub(crate) async fn video_finish(self: &Arc<Self>, device: &str, id: &str) -> Result<View, ErrorBody> {
        let upload = self.video_of(device, id)?;
        if *upload.received.lock().await != upload.size {
            return Ok(upload.view().await);
        }
        let mut stage = upload.stage.subscribe();
        if !upload.started.swap(true, Ordering::Relaxed) {
            upload.stage.send_replace(Stage::Moving { moved: 0 });
            let (host, upload) = (self.clone(), upload.clone());
            tokio::spawn(async move {
                let result = host.video_move(&upload).await;
                // 취소와 겹치지 않게 잠금 안에서 정한다: 취소는 `started`를 보고 파일을 지운다
                let _writing = upload.received.lock().await;
                let stage = result.unwrap_or_else(|e| Stage::Failed {
                    // agent와의 연결 문제면 받은 파일을 두고 옮기기만 다시 한다
                    retry: matches!(e.code, ErrorCode::AgentDisconnected | ErrorCode::Timeout)
                        && !upload.cancelled.load(Ordering::Relaxed),
                    message: e.message,
                });
                if stage.holds_file() {
                    upload.stage.send_replace(stage);
                    upload.started.store(false, Ordering::Relaxed);
                } else {
                    drop_file(&upload.file);
                    upload.stage.send_replace(stage);
                }
            });
        }
        let ended = |s: &Stage| matches!(s, Stage::Done { .. } | Stage::Failed { .. });
        // 시한이 지나면 지금 진행을 답한다
        let _ = tokio::time::timeout(WAIT, stage.wait_for(ended)).await;
        Ok(upload.view().await)
    }

    pub(crate) async fn video_cancel(&self, device: &str, id: &str) -> Result<(), ErrorBody> {
        let upload = self.video_of(device, id)?;
        upload.cancelled.store(true, Ordering::Relaxed);
        // 쓰는 중인 조각이 끝난 뒤 지운다. 옮기는 중이면 옮기는 쪽이 멈추고 지운다
        let _writing = upload.received.lock().await;
        self.video_uploads.lock().unwrap().remove(id);
        if !upload.started.load(Ordering::Relaxed) {
            drop_file(&upload.file);
        }
        Ok(())
    }

    /// 옮기는 동안에도 취소와 기기 폐기를 따른다
    fn video_allowed(&self, upload: &Upload) -> Result<(), ErrorBody> {
        if upload.cancelled.load(Ordering::Relaxed) {
            Err(cancelled())
        } else if self.is_revoked(&upload.device) {
            Err(err(ErrorCode::Unauthorized, "기기가 폐기됐다"))
        } else {
            Ok(())
        }
    }

    async fn video_move(self: &Arc<Self>, upload: &Arc<Upload>) -> Result<Stage, ErrorBody> {
        let actor = format!("device:{}", upload.device);
        let allowed = || self.video_allowed(upload);
        allowed()?;
        let (path, pane) = match &upload.target {
            Target::Project(project) => (self.video_store(project, upload).await?, None),
            Target::Coordinator { project, pane, machine } => {
                let relative = self.video_store(project, upload).await?;
                let path = self.project_dir(project)?.join(relative).to_string_lossy().into_owned();
                (path, Some((pane, machine)))
            }
            Target::Pane { pane, machine } => {
                let conn = self.live_conn(machine)?;
                let file = upload.file.clone();
                let (ext, sha) =
                    tokio::task::spawn_blocking(move || file_ext(&file).and_then(|e| Ok((e, sha256_file(&file)?))))
                        .await
                        .map_err(internal)?
                        .map_err(internal)?;
                let att = format!("{}.{ext}", hex::encode(rand::random::<[u8; 8]>()));
                let path = send_file(&upload.file, upload.size, &sha, |offset, data, eof| {
                    upload.stage.send_replace(Stage::Moving { moved: offset });
                    let allowed = allowed();
                    let request =
                        AgentRequest::AttachWrite { session: pane.clone(), att: att.clone(), offset, data, eof };
                    let conn = conn.clone();
                    async move {
                        allowed?;
                        conn.request(request).await
                    }
                })
                .await?;
                (path, Some((pane, machine)))
            }
        };
        allowed()?;
        let (inserted, note) = match pane {
            Some((pane, machine)) if upload.insert => self.attach_insert(pane, machine, &path).await,
            _ => (false, None),
        };
        let name = path.rsplit(['/', '\\']).next().unwrap_or_default();
        self.db.audit(&actor, "video_upload", &format!("{name} {} bytes inserted={inserted}", upload.size));
        Ok(Stage::Done { path, inserted, note })
    }

    /// 프로젝트 `uploads/<내용 hash>.<확장자>`로 옮긴다. 첨부 잠금은 이름을 바꾸는 동안만 잡는다: 백업 snapshot을 막지 않는다
    async fn video_store(self: &Arc<Self>, project: &str, upload: &Arc<Upload>) -> Result<String, ErrorBody> {
        let dir = self.project_dir(project)?.join("uploads");
        let (host, upload) = (self.clone(), upload.clone());
        tokio::task::spawn_blocking(move || {
            let source = &upload.file;
            let ext = file_ext(source).map_err(internal)?;
            let sha = sha256_file(source).map_err(internal)?;
            let name = format!("{}.{ext}", &sha[..16]);
            let path = dir.join(&name);
            std::fs::create_dir_all(&dir).map_err(internal)?;
            // 상태 폴더와 프로젝트가 다른 디스크일 수 있다: 같은 폴더의 숨은 임시 파일로 먼저 옮긴다
            let staged = dir.join(format!(".{}.part", upload.id));
            let done = (|| {
                if std::fs::rename(source, &staged).is_err() {
                    std::fs::copy(source, &staged).map_err(internal)?;
                }
                let _writing = host.files_writing()?;
                host.video_allowed(&upload)?;
                match path.symlink_metadata() {
                    // 다시 올렸으니 보관 기간도 다시 센다
                    Ok(m) if m.is_file() && sha256_file(&path).is_ok_and(|have| have == sha) => {
                        std::fs::OpenOptions::new()
                            .write(true)
                            .open(&path)
                            .and_then(|f| f.set_modified(std::time::SystemTime::now()))
                            .map_err(internal)
                    }
                    Ok(_) => Err(err(
                        ErrorCode::BadRequest,
                        format!(
                            "uploads/{name}의 기존 내용이 올린 파일과 다르다. 기존 파일을 보존했으니 원본을 확인한다"
                        ),
                    )),
                    Err(_) => std::fs::rename(&staged, &path).map_err(internal),
                }
            })();
            if staged.exists() {
                drop_file(&staged);
            }
            done.map(|()| format!("uploads/{name}"))
        })
        .await
        .map_err(internal)?
    }
}

fn file_ext(path: &Path) -> std::io::Result<&'static str> {
    use std::io::Read;
    let mut head = Vec::with_capacity(HEAD);
    std::fs::File::open(path)?.take(HEAD as u64).read_to_end(&mut head)?;
    video_extension(&head).ok_or_else(|| std::io::Error::other("MP4·MOV·WebM 영상이 아니다"))
}

/// 파일을 `ATTACH_CHUNK`씩 읽어 agent에 차례로 쓰고 agent가 저장한 경로를 돌려준다. 파일 전체를 메모리에 올리지 않는다
pub(crate) async fn send_file<F, Fut>(path: &Path, size: u64, sha: &str, mut write: F) -> Result<String, ErrorBody>
where
    F: FnMut(u64, B64, bool) -> Fut,
    Fut: Future<Output = Result<AgentResponse, ErrorBody>>,
{
    use tokio::io::AsyncReadExt;
    let mut file = tokio::fs::File::open(path).await.map_err(internal)?;
    let mut offset = 0;
    loop {
        let len = (size - offset).min(aaa_proto::ATTACH_CHUNK as u64);
        let mut data = vec![0; len as usize];
        file.read_exact(&mut data).await.map_err(internal)?;
        let eof = offset + len == size;
        let response = write(offset, B64(data), eof).await?;
        offset += len;
        if !eof {
            continue;
        }
        return match response {
            AgentResponse::Attached { path, sha256 } if sha256 == sha => Ok(path),
            AgentResponse::Attached { .. } => Err(err(ErrorCode::Internal, "저장한 파일의 sha256이 보낸 것과 다르다")),
            _ => Err(err(ErrorCode::Internal, "첨부 저장 응답이 없다")),
        };
    }
}

#[cfg(test)]
mod tests;
