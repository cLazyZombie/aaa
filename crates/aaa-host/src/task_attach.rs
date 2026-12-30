//! task 첨부(plan §8.327, 사용자 10-20 「할일에 이미지 첨부할수있게 해」, 18:3x 「md·html 문서도 task에 첨부(링크)」).
//!
//! - 올린 파일은 coordinator 대화 첨부와 같은 프로젝트 `uploads/`에 둔다(새 저장소를 만들지 않는다). 이름은 내용 sha256 앞 16자 +
//!   확장자라 같은 파일을 두 번 붙여도 하나다. 그림은 signature로 확장자를 정하고(PNG·JPEG·GIF·WebP), 문서(md·html)는 웹이 알린
//!   종류를 UTF-8 글인지 보고 받는다.
//! - TASKS.md에는 메모 한 줄로 적는다(사람이 읽는 Markdown, 프로젝트 폴더 기준 상대 경로): 그림 `![그림](uploads/<이름>)`,
//!   문서 `[제목](uploads/<이름>.md)`, 보고서 안 문서 `[제목](library/<보고서>/<경로>)`, 바깥 주소 `[제목](https://…)`. 이 모듈은
//!   줄을 쓰지 않는다: 웹이 `task_edit`로 메모를 고친다(충돌·기록·되살리기가 그대로 간다).
//! - task나 첨부 줄을 지워도 파일은 지우지 않는다: 기록의 되살리기가 같은 줄을 돌려놓으면 그대로 보인다.
//! - `--from-task`로 thread를 띄우면 메모가 가리키는 host 파일(uploads·library)을 그 머신 작업 폴더 `attachments/`에 복사하고
//!   할 일 글의 경로를 `attachments/<이름>`으로 바꾼다(`WorkAttachWrite`, 다른 머신이어도 같다). 이 기능이 없는 agent면 시작을
//!   거부한다: host 경로를 brief에 넣으면 다른 머신에서는 열 수 없다. 바깥 주소는 그대로 둔다.

use std::sync::Arc;

use aaa_common::util::{is_video_name, sha256_file};
use aaa_proto::{AgentRequest, AgentResponse, B64, DeviceRole, ErrorBody, ErrorCode};
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};

use crate::orch::ThreadRec;
use crate::{Host, err};

/// 파일 한 개 상한(대화 첨부와 같다)
pub(crate) const MAX_BYTES: u64 = 16 << 20;
/// agent 기능: 작업 폴더 `attachments/` 쓰기
pub(crate) const FEATURE: &str = "work_attach.v1";

/// thread 작업 폴더로 넘길 파일 하나: 거기 쓸 이름과 host 프로젝트 폴더 안 원본
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub(crate) struct TaskFile {
    pub name: String,
    pub src: String,
    /// 그 머신 작업 폴더에 한 번 썼다: 다시 시작할 때 원본이 없거나 바뀌었어도 그 사본이 있어 건너뛸 수 있다
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub sent: bool,
}

/// uploads·attachments 안 이름(`<16 hex>.<png|jpg|gif|webp|mp4|webm|mov|md|html>`)인가
pub(crate) fn valid_name(name: &str) -> bool {
    let Some((stem, ext)) = name.split_once('.') else { return false };
    stem.len() == 16
        && stem.chars().all(|c| c.is_ascii_hexdigit() && !c.is_ascii_uppercase())
        && matches!(ext, "png" | "jpg" | "gif" | "webp" | "mp4" | "webm" | "mov" | "md" | "html")
}

/// 그 이름의 파일 한 개 상한
pub(crate) fn max_bytes(name: &str) -> u64 {
    if is_video_name(name) { aaa_proto::VIDEO_MAX_BYTES } else { MAX_BYTES }
}

/// 받는 문서 종류 → 확장자(htm·markdown은 같은 것으로)
pub(crate) fn doc_ext(kind: &str) -> Option<&'static str> {
    match kind {
        "md" | "markdown" => Some("md"),
        "html" | "htm" => Some("html"),
        _ => None,
    }
}

pub(crate) fn mime(name: &str) -> &'static str {
    match name.rsplit('.').next() {
        Some("png") => "image/png",
        Some("jpg") => "image/jpeg",
        Some("gif") => "image/gif",
        Some("md") => "text/markdown; charset=utf-8",
        Some("html") => "text/html; charset=utf-8",
        _ => "image/webp",
    }
}

/// `library/<보고서>/<경로>`의 (보고서, 경로). 경로는 md·html 문서만
fn library_ref(target: &str) -> Option<(&str, &str)> {
    let (name, path) = target.strip_prefix("library/")?.split_once('/')?;
    let doc = path.rsplit('.').next().is_some_and(|e| doc_ext(&e.to_ascii_lowercase()).is_some());
    (crate::library::safe_rel(name) && !name.contains('/') && crate::library::safe_rel(path) && doc)
        .then_some((name, path))
}

/// 메모 글이 가리키는 host 파일의 경로들(`](uploads/…)`·`](library/…)`, 처음 나온 차례, 겹치지 않게)
pub(crate) fn refs(text: &str) -> Vec<String> {
    let mut out: Vec<String> = Vec::new();
    for (at, _) in text.match_indices("](") {
        let rest = &text[at + 2..];
        let Some(end) = rest.find(')') else { continue };
        let target = &rest[..end];
        let ok = target.strip_prefix("uploads/").is_some_and(valid_name) || library_ref(target).is_some();
        if ok && !out.iter().any(|n| n == target) {
            out.push(target.to_string());
        }
    }
    out
}

impl Host {
    /// 웹이 붙인 파일을 프로젝트 `uploads/`에 쓰고 메모에 적을 상대 경로(`uploads/<이름>`)를 돌려준다. `kind`는 문서 종류(md·html),
    /// 없으면 그림이다
    pub(crate) fn task_file_save(
        &self,
        role: DeviceRole,
        actor: &str,
        project: &str,
        kind: Option<&str>,
        bytes: &[u8],
    ) -> Result<String, ErrorBody> {
        if !role.can_control() {
            return Err(err(ErrorCode::Forbidden, "보기 권한으로는 첨부할 수 없다"));
        }
        if actor.strip_prefix("device:").is_some_and(|d| self.is_revoked(d)) {
            return Err(err(ErrorCode::Unauthorized, "기기가 폐기됐다"));
        }
        let saved = self.save_uploads(actor, project, kind, &[bytes])?;
        Ok(saved.into_iter().next().unwrap())
    }

    /// 인증된 음성 메시지에 한정한다. 음성 호출자에게 웹 조작 기기 역할이나 문서 쓰기를 주지 않는다.
    pub(crate) fn save_voice_images(&self, project: &str, files: &[&[u8]]) -> Result<Vec<String>, ErrorBody> {
        self.save_uploads("voice", project, None, files)
    }

    /// 한 메시지의 그림들을 같은 백업·저장 잠금 안에서 쓴다. 실패하면 이번에 새로 쓴 것만 거둔다.
    fn save_uploads(
        &self,
        actor: &str,
        project: &str,
        kind: Option<&str>,
        files: &[&[u8]],
    ) -> Result<Vec<String>, ErrorBody> {
        let project_dir = self.project_dir(project)?;
        let dir = project_dir.join("uploads");
        let _w = self.files_writing()?;
        if project_dir.is_symlink() || dir.is_symlink() {
            return Err(err(ErrorCode::Forbidden, "첨부 폴더는 링크일 수 없다"));
        }
        let mut created = Vec::new();
        let mut saved = Vec::new();
        for &bytes in files {
            let result = Self::upload_name(kind, bytes).and_then(|name| {
                if Self::upload_store(&dir, &name, bytes)? {
                    created.push(dir.join(&name));
                }
                Ok(name)
            });
            match result {
                Ok(name) => saved.push(format!("uploads/{name}")),
                Err(error) => {
                    for path in created {
                        if let Err(e) = std::fs::remove_file(path) {
                            tracing::error!(%e, "실패한 첨부 묶음의 새 파일 정리 실패");
                        }
                    }
                    return Err(error);
                }
            }
        }
        for (relative, bytes) in saved.iter().zip(files) {
            let name = relative.trim_start_matches("uploads/");
            self.db.audit(actor, "task_file", &format!("{project} {name} {} bytes", bytes.len()));
        }
        Ok(saved)
    }

    fn upload_name(kind: Option<&str>, bytes: &[u8]) -> Result<String, ErrorBody> {
        if bytes.is_empty() || bytes.len() as u64 > MAX_BYTES {
            return Err(err(ErrorCode::BadRequest, "파일은 1바이트부터 16MiB까지 첨부한다"));
        }
        let ext = match kind {
            None => aaa_common::util::image_extension(bytes)
                .ok_or_else(|| err(ErrorCode::BadRequest, "그림은 PNG·JPEG·GIF·WebP만 첨부한다"))?,
            Some(k) => {
                let ext = doc_ext(k).ok_or_else(|| err(ErrorCode::BadRequest, "문서는 md·html만 첨부한다"))?;
                if std::str::from_utf8(bytes)
                    .as_ref()
                    .inspect_err(|error| aaa_common::diagnostic::observe(*error, "성공 여부만 쓰는 분기의 하위 오류"))
                    .is_err()
                    || bytes.contains(&0)
                {
                    return Err(err(ErrorCode::BadRequest, "문서가 UTF-8 글이 아니다"));
                }
                ext
            }
        };
        Ok(format!("{}.{ext}", &hex::encode(Sha256::digest(bytes))[..16]))
    }

    /// 새 파일이면 true. 같은 이름의 다른 내용·symlink는 덮지 않는다.
    fn upload_store(dir: &std::path::Path, name: &str, bytes: &[u8]) -> Result<bool, ErrorBody> {
        let path = dir.join(name);
        // 이름은 hash의 일부이므로 기존 바이트도 확인한다. 바뀐 파일·충돌·symlink는 덮지 않는다.
        match path.symlink_metadata() {
            Ok(m) if m.is_file() => {
                let same = m.len() == bytes.len() as u64
                    && std::fs::read(&path).map_err(|e| err(ErrorCode::Internal, e.to_string()))? == bytes;
                if !same {
                    return Err(err(
                        ErrorCode::BadRequest,
                        format!(
                            "uploads/{name}의 기존 내용이 올린 파일과 다르다. 기존 파일을 보존했으니 원본을 확인한다"
                        ),
                    ));
                }
            }
            Ok(_) => return Err(err(ErrorCode::Internal, format!("uploads/{name}가 일반 파일이 아니다"))),
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => {
                std::fs::create_dir_all(dir)
                    .and_then(|_| aaa_common::private_file::write(&path, bytes))
                    .map_err(|e| err(ErrorCode::Internal, e.to_string()))?;
                return Ok(true);
            }
            Err(e) => return Err(err(ErrorCode::Internal, e.to_string())),
        }
        Ok(false)
    }

    /// 화면이 재생할 영상의 경로. 읽는 조건은 `task_file_read`와 같다
    pub(crate) fn task_file_path(&self, project: &str, name: &str) -> Result<std::path::PathBuf, ErrorBody> {
        if !valid_name(name) {
            return Err(err(ErrorCode::BadRequest, "첨부 이름 꼴이 아니다"));
        }
        let path = self.project_dir(project)?.join("uploads").join(name);
        match path.symlink_metadata() {
            Ok(m) if m.is_file() => Ok(path),
            Ok(_) => Err(err(ErrorCode::BadRequest, "일반 파일이 아니다")),
            Err(source_error) => Err(aaa_common::diagnostic::context(
                source_error,
                err(ErrorCode::NotFound, format!("uploads/{name}가 없다")),
            )),
        }
    }

    /// 화면이 그릴·열 파일(보기 권한도 읽는다). 이름 꼴만 받고 uploads 밖·symlink는 읽지 않는다
    pub(crate) fn task_file_read(&self, project: &str, name: &str) -> Result<Vec<u8>, ErrorBody> {
        if !valid_name(name) {
            return Err(err(ErrorCode::BadRequest, "첨부 이름 꼴이 아니다"));
        }
        let path = self.project_dir(project)?.join("uploads").join(name);
        match path.symlink_metadata() {
            Ok(m) if m.is_file() && m.len() <= MAX_BYTES => {
                std::fs::read(&path).map_err(|e| err(ErrorCode::Internal, e.to_string()))
            }
            Ok(_) => Err(err(ErrorCode::BadRequest, "일반 파일이 아니거나 너무 크다")),
            Err(source_error) => {
                aaa_common::diagnostic::observe(&source_error, "오류 뒤 기존 복구·거부 분기를 따른다");
                Err(err(ErrorCode::NotFound, format!("uploads/{name}가 없다")))
            }
        }
    }

    /// `--from-task`의 첨부: 메모가 가리키는 host 파일을 고르고 할 일 글의 경로를 `attachments/<이름>`으로 바꾼다. 없는 파일
    /// (보고서 사본이 agent에만 있는 것 포함)은 넘기지 않고 경고 한 줄로 알린다
    pub(crate) fn task_attachments(&self, project: &str, task: &mut String) -> (Vec<TaskFile>, Vec<String>) {
        let Ok(dir) = self
            .project_dir(project)
            .inspect_err(|error| aaa_common::diagnostic::observe(error, "선택 자료 실패 뒤 기존 복구·거부를 따른다"))
        else {
            return (vec![], vec![]);
        };
        let mut found: Vec<TaskFile> = Vec::new();
        let mut missing = Vec::new();
        for target in refs(task) {
            let file = if let Some(name) = target.strip_prefix("uploads/") {
                dir.join("uploads")
                    .join(name)
                    .symlink_metadata()
                    .inspect_err(|error| aaa_common::diagnostic::observe(error, "성공 여부만 쓰는 분기의 하위 오류"))
                    .is_ok_and(|m| m.is_file() && m.len() <= max_bytes(name))
                    .then(|| TaskFile { name: name.to_string(), src: target.clone(), sent: false })
            } else {
                // 보고서 안 문서: 내용 hash로 이름을 붙인다(보고서마다 같은 이름 plan.md가 겹치지 않는다)
                library_ref(&target).and_then(|(report, path)| {
                    let bytes = self
                        .report_doc_bytes(project, report, path, MAX_BYTES)
                        .inspect_err(|error| {
                            aaa_common::diagnostic::observe(error, "선택 자료를 읽지 못해 기존 fallback을 쓴다")
                        })
                        .ok()?;
                    let ext = doc_ext(&path.rsplit('.').next()?.to_ascii_lowercase())?;
                    Some(TaskFile {
                        name: format!("{}.{ext}", &hex::encode(Sha256::digest(&bytes))[..16]),
                        src: target.clone(),
                        sent: false,
                    })
                })
            };
            match file {
                Some(f) => {
                    *task = task.replace(&format!("]({target})"), &format!("](attachments/{})", f.name));
                    if !found.iter().any(|x| x.name == f.name) {
                        found.push(f);
                    }
                }
                None => missing.push(target),
            }
        }
        let warnings = (!missing.is_empty())
            .then(|| format!("task 첨부 {}개가 host에 없어 넘기지 않았다: {}", missing.len(), missing.join(", ")))
            .into_iter()
            .collect();
        (found, warnings)
    }

    /// 세션을 띄우기 전에 task 첨부를 그 머신 작업 폴더 `attachments/`에 쓴다(시작·다시 시작 공통)
    pub(crate) async fn task_attach_transfer(self: &Arc<Self>, rec: &ThreadRec) -> Result<(), ErrorBody> {
        if rec.attachments.is_empty() {
            return Ok(());
        }
        if !self.machine_feature(&rec.machine_id, FEATURE) {
            return Err(err(
                ErrorCode::Unavailable,
                format!(
                    "{} agent가 task 첨부를 받지 못한다({FEATURE} 없음). 그 머신 aaa를 갱신한다",
                    self.machine_name(&rec.machine_id)
                ),
            ));
        }
        if rec.attachments.iter().any(|f| is_video_name(&f.name)) {
            self.video_ready(&rec.machine_id)?;
        }
        let work_dir = rec.work_dir.clone().ok_or_else(|| err(ErrorCode::Internal, "작업 폴더 기록이 없다"))?;
        let dir = self.project_dir(&rec.project)?;
        let conn = self.live_conn(&rec.machine_id)?;
        let mut sent = Vec::new();
        for f in &rec.attachments {
            if is_video_name(&f.name) {
                match work_attach_file(&conn, &work_dir, &f.name, &dir.join("uploads").join(&f.name)).await {
                    Ok(()) => sent.push(f.name.clone()),
                    Err(e) if f.sent && e.code == ErrorCode::NotFound => {
                        tracing::warn!(thread = %rec.id, src = %f.src, "task 첨부를 다시 넘기지 않는다(앞 사본을 쓴다): {}", e.message);
                    }
                    Err(e) => return Err(err(e.code, format!("task 첨부 {}를 넘기지 못했다: {}", f.src, e.message))),
                }
                continue;
            }
            let read = if let Some((report, path)) = library_ref(&f.src) {
                self.report_doc_bytes(&rec.project, report, path, MAX_BYTES)
            } else if f.src.strip_prefix("uploads/").is_some_and(valid_name) {
                std::fs::read(dir.join(&f.src)).map_err(|e| err(ErrorCode::NotFound, e.to_string()))
            } else {
                Err(err(ErrorCode::BadRequest, "첨부 원본 꼴이 아니다"))
            };
            // 원본은 이름(내용 hash)과 같은 내용이어야 넘긴다(바뀐 live 보고서를 그 이름에 덮지 않는다)
            let read = read.and_then(|b| {
                if b.is_empty() || b.len() as u64 > MAX_BYTES {
                    return Err(err(ErrorCode::BadRequest, "1바이트~16MiB가 아니다"));
                }
                if !hex::encode(Sha256::digest(&b)).starts_with(f.name.split('.').next().unwrap_or_default()) {
                    let message = if f.src.starts_with("uploads/") {
                        format!(
                            "첨부 {}의 이름과 내용 해시가 다르다. 원본이 바뀌었거나 무작위 이름을 쓰던 예전 대화 첨부일 수 있다. \
                             원본 파일을 확인한 뒤 할 일에 다시 첨부하고 메모의 옛 링크를 새 링크로 바꾼다. 기존 파일은 보존했다",
                            f.name
                        )
                    } else {
                        format!(
                            "원본이 바뀌어 이름({})과 내용이 다르다. 같은 첨부로 다시 시작해도 해결되지 않는다. \
                             검수 기준을 고정하려면 할 일에 보존 판의 문서(library/r-NNNN/<경로>)를 지정한다. \
                             최신 내용으로 검수하려면 변경분을 확인하고 할 일에 문서를 다시 첨부한다. 첨부를 바꾼 뒤 예약을 갱신한다.",
                            f.name
                        )
                    };
                    return Err(err(ErrorCode::BadRequest, message));
                }
                Ok(b)
            });
            let bytes = match read {
                Ok(b) => b,
                // 한 번 쓴 사본이 작업 폴더에 있다(지운 보고서·정리한 uploads 뒤의 다시 시작): 막지 않고 넘기지 않는다
                Err(e) if f.sent => {
                    tracing::warn!(thread = %rec.id, src = %f.src, "task 첨부를 다시 넘기지 않는다(앞 사본을 쓴다): {}", e.message);
                    continue;
                }
                // 아직 쓴 적이 없다: brief가 「복사해 두었다」고 하지 않게 시작을 멈춘다
                Err(e) => return Err(err(e.code, format!("task 첨부 {}를 넘기지 못했다: {}", f.src, e.message))),
            };
            work_attach_write(&conn, &work_dir, &f.name, &bytes).await?;
            sent.push(f.name.clone());
        }
        if rec.attachments.iter().any(|f| !f.sent) {
            self.update_rec(&rec.project, &rec.id, |r| {
                r.attachments.iter_mut().filter(|f| sent.contains(&f.name)).for_each(|f| f.sent = true)
            })?;
        }
        Ok(())
    }
}

/// `uploads/`의 영상 하나를 그 머신 작업 폴더로 흘려보낸다. 이름(내용 hash)과 내용이 같은 일반 파일이어야 한다
pub(crate) async fn work_attach_file(
    conn: &crate::AgentConn,
    work_dir: &str,
    name: &str,
    path: &std::path::Path,
) -> Result<(), ErrorBody> {
    let meta = path
        .symlink_metadata()
        .map_err(|e| aaa_common::diagnostic::context(e, err(ErrorCode::NotFound, "원본 파일이 없다")))?;
    if !meta.is_file() || meta.len() == 0 || meta.len() > max_bytes(name) {
        return Err(err(ErrorCode::BadRequest, format!("1바이트~{}MiB 일반 파일이 아니다", max_bytes(name) >> 20)));
    }
    let source = path.to_path_buf();
    let sha = tokio::task::spawn_blocking(move || sha256_file(&source))
        .await
        .map_err(crate::orch::internal)?
        .map_err(crate::orch::internal)?;
    if !sha.starts_with(name.split('.').next().unwrap_or_default()) {
        return Err(err(ErrorCode::BadRequest, "이름과 내용 해시가 다르다. 다시 붙인다"));
    }
    crate::video_upload::send_file(path, meta.len(), &sha, |offset, data, eof| {
        let request = AgentRequest::WorkAttachWrite { work_dir: work_dir.into(), att: name.into(), offset, data, eof };
        let conn = conn.clone();
        async move { conn.request(request).await }
    })
    .await
    .map(|_| ())
}

/// 파일 하나를 그 머신 작업 폴더 `attachments/<name>`에 조각으로 쓰고, agent가 돌려준 sha256이 보낸 내용과 같은지 본다
pub(crate) async fn work_attach_write(
    conn: &crate::AgentConn,
    work_dir: &str,
    name: &str,
    bytes: &[u8],
) -> Result<(), ErrorBody> {
    let want = hex::encode(Sha256::digest(bytes));
    let mut saved = false;
    for (i, chunk) in bytes.chunks(aaa_proto::ATTACH_CHUNK).enumerate() {
        let offset = i * aaa_proto::ATTACH_CHUNK;
        let response = conn
            .request(AgentRequest::WorkAttachWrite {
                work_dir: work_dir.to_string(),
                att: name.to_string(),
                offset: offset as u64,
                data: B64(chunk.to_vec()),
                eof: offset + chunk.len() == bytes.len(),
            })
            .await?;
        if let AgentResponse::Attached { sha256, .. } = response {
            if sha256 != want {
                return Err(err(ErrorCode::Internal, format!("넘긴 첨부 {name}의 sha256이 다르다")));
            }
            saved = true;
        }
    }
    if !saved {
        return Err(err(ErrorCode::Internal, format!("첨부 {name} 저장 응답이 없다")));
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn refs_cover_uploads_and_report_docs() {
        let a = "0123456789abcdef.png";
        let b = "fedcba9876543210.md";
        let text = format!(
            "고칠 화면\n![그림](uploads/{a})\n[계획](uploads/{b}) 둘째\n![다시](uploads/{a})\n[계획서](library/t-0482/plan.md)\n\
             [보고서](library/automation-design/index.html)\n[밖](uploads/../x.png)\n[링크](uploads/{a}.txt)\n\
             [숨김](library/t-0001/.git/x.md)\n[위로](library/t-0001/../x.md)\n[그림 파일](library/t-0001/shot.png)\n[바깥](https://example.com/a.md)"
        );
        assert_eq!(
            refs(&text),
            [
                format!("uploads/{a}"),
                format!("uploads/{b}"),
                "library/t-0482/plan.md".into(),
                "library/automation-design/index.html".into()
            ]
        );
        for bad in
            ["0123456789ABCDEF.png", "0123456789abcdef.exe", "x.png", "../0123456789abcdef.png", "0123456789abcdef.htm"]
        {
            assert!(!valid_name(bad), "{bad}");
        }
        assert_eq!((doc_ext("htm"), doc_ext("markdown"), doc_ext("pdf")), (Some("html"), Some("md"), None));
    }

    /// 올리기: 보기 권한·폐기한 기기는 쓰기 전에 거부하고, 그림은 signature, 문서는 UTF-8 글만 받으며, 같은 내용은 파일 하나다.
    /// 읽기는 이름 꼴만 받고 uploads 안 symlink는 읽지 않는다
    #[test]
    fn upload_rules() {
        let state = std::env::temp_dir().join(format!("aaa-task-upload-{}", aaa_common::util::new_id()));
        let mut cfg = aaa_config::HostConfig::default();
        cfg.notify.web_push = false;
        cfg.projects.root = state.join("projects").display().to_string();
        let h = Host::open(cfg, state.clone()).unwrap();
        h.project_create("demo", Default::default(), "test").unwrap();
        let uploads = h.project_dir("demo").unwrap().join("uploads");
        let png = b"\x89PNG\r\n\x1a\n\0\0\0\rIHDR".to_vec();
        let save =
            |role, actor: &str, kind: Option<&str>, bytes: &[u8]| h.task_file_save(role, actor, "demo", kind, bytes);
        let code = |r: Result<String, ErrorBody>| r.unwrap_err().code;
        assert_eq!(code(save(DeviceRole::Reader, "device:r", None, &png)), ErrorCode::Forbidden);
        h.revoked_devices.lock().unwrap().insert("gone".into());
        assert_eq!(code(save(DeviceRole::Controller, "device:gone", None, &png)), ErrorCode::Unauthorized);
        let files = || std::fs::read_dir(&uploads).map(|d| d.count()).unwrap_or(0);
        assert_eq!(files(), 0, "거부한 올리기가 파일을 남겼다");
        assert_eq!(
            code(save(DeviceRole::Controller, "device:c", None, b"<svg/>")),
            ErrorCode::BadRequest,
            "signature 없는 그림"
        );
        assert_eq!(
            code(save(DeviceRole::Controller, "device:c", Some("md"), b"a\0b")),
            ErrorCode::BadRequest,
            "NUL 든 문서"
        );
        assert_eq!(
            code(save(DeviceRole::Controller, "device:c", Some("md"), &[0xff, 0xfe])),
            ErrorCode::BadRequest,
            "UTF-8 아님"
        );
        assert_eq!(
            code(save(DeviceRole::Controller, "device:c", Some("pdf"), b"x")),
            ErrorCode::BadRequest,
            "문서 종류"
        );
        let img = save(DeviceRole::Controller, "device:c", None, &png).unwrap();
        assert_eq!(save(DeviceRole::Controller, "device:c", None, &png).unwrap(), img, "같은 내용은 같은 이름");
        assert_eq!(img, format!("uploads/{}.png", &hex::encode(Sha256::digest(&png))[..16]));
        let doc = save(DeviceRole::Controller, "device:c", Some("html"), b"<script>1</script>").unwrap();
        assert!(doc.ends_with(".html"), "{doc}");
        assert_eq!(files(), 2);
        assert_eq!(h.task_file_read("demo", img.trim_start_matches("uploads/")).unwrap(), png);
        // 같은 이름에 다른 내용이 있으면 성공했다고 돌려주거나 덮지 않는다(대화와 task가 함께 쓰는 저장 경계).
        let changed = b"\x89PNG\r\n\x1a\nchanged!";
        std::fs::write(h.project_dir("demo").unwrap().join(&img), changed).unwrap();
        let e = save(DeviceRole::Controller, "device:c", None, &png).unwrap_err();
        assert_eq!(e.code, ErrorCode::BadRequest);
        assert!(e.message.contains("기존 내용이 올린 파일과 다르다"), "{e:?}");
        assert_eq!(h.task_file_read("demo", img.trim_start_matches("uploads/")).unwrap(), changed);
        assert_eq!(h.task_file_read("demo", "../TASKS.md").unwrap_err().code, ErrorCode::BadRequest);
        #[cfg(unix)]
        {
            std::os::unix::fs::symlink(state.join("projects/demo/TASKS.md"), uploads.join("0123456789abcdef.md"))
                .unwrap();
            assert!(h.task_file_read("demo", "0123456789abcdef.md").is_err(), "symlink를 읽었다");
        }
        let _ = std::fs::remove_dir_all(&state);
    }

    /// 첨부를 받지 못하는 옛 agent(`work_attach.v1` 없음)에는 thread 기록을 만들기 전에 거부한다: 넘기지 못한 host 경로를
    /// brief에 남기지 않는다. 받는 agent로 넘기는 길은 m13 `task_attachments_reach_a_remote_agent`가 본다
    #[tokio::test]
    async fn old_agent_is_refused_before_a_record() {
        let state = std::env::temp_dir().join(format!("aaa-task-attach-{}", aaa_common::util::new_id()));
        let mut cfg = aaa_config::HostConfig::default();
        cfg.notify.web_push = false;
        cfg.projects.root = state.join("projects").display().to_string();
        let h = Host::open(cfg, state.clone()).unwrap();
        h.project_create("demo", Default::default(), "test").unwrap();
        h.agent_connected(
            &aaa_proto::AgentHello {
                proto: aaa_proto::AGENT_LINK,
                machine_id: "m".into(),
                machine_name: "mac-a".into(),
                boot_id: "boot".into(),
                os: "test".into(),
                arch: "test".into(),
                software: "test".into(),
                features: vec![],
                dev_mode: false,
                sha256: None,
                selfcheck: None,
                sessions: vec![],
                identity: None,
                harness: vec![],
            },
            false,
            crate::AgentConn::new(aaa_common::conn::spawn_writer(tokio::io::sink(), aaa_proto::MAX_FRAME), 1),
        );
        let start = crate::orch::StartArgs {
            automatic_workspace: None,
            start_task: None,
            pool: None,
            over_limit: None,
            reservation: None,
            machine_override: None,
            holds: vec![],
            project: "demo".into(),
            title: "첨부 일".into(),
            machine: Some("mac-a".into()),
            profile: String::new(),
            kind: aaa_proto::ThreadKind::Dir,
            repo: None,
            base: None,
            task: "첨부 일\n![그림](attachments/0123456789abcdef.png)".into(),
            role: aaa_proto::Role::Worker,
            account: None,
            attachments: vec![TaskFile {
                name: "0123456789abcdef.png".into(),
                src: "uploads/0123456789abcdef.png".into(),
                sent: false,
            }],
            design: None,
        };
        let e = h.thread_start(start, "test").await.unwrap_err();
        assert_eq!(e.code, ErrorCode::Unavailable, "{e:?}");
        assert!(e.message.contains("mac-a") && e.message.contains(FEATURE), "{}", e.message);
        assert!(h.db.threads(Some("demo")).unwrap().is_empty(), "거부한 시작이 thread 기록을 남겼다");
        let _ = std::fs::remove_dir_all(&state);
    }
}
