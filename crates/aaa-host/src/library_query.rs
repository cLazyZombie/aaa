//! 보고서 목록·용량처럼 파일과 원장을 많이 읽는 요청의 자리(t-3499).
//! async 일꾼에서 돌리거나 std 잠금을 기다리면 그 일꾼에 줄 선 다른 요청까지 멈춘다. 그래서 blocking 자리에서 돌리고,
//! 같은 때 온 같은 요청은 한 번만 셈해 나눠 갖는다.
use std::collections::VecDeque;
use std::future::Future;
use std::sync::atomic::{AtomicU64, AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};

use aaa_proto::{ErrorBody, ErrorCode, FrontResponse, JsonPageQuery, LibraryReport};

use crate::{Host, err, front, orch::internal};

type Reports = Result<Arc<Vec<LibraryReport>>, ErrorBody>;

#[derive(Default)]
pub(crate) struct Queries {
    usage: Shared<Result<FrontResponse, ErrorBody>>,
    /// 공유 링크를 뺀 목록과 넣은 목록
    reports: [Shared<Reports>; 2],
    /// 이어 읽는 중인 긴 답(오래된 것부터)
    pages: Mutex<VecDeque<Pages>>,
}

/// 첫 페이지를 낸 판. 보고서는 수시로 바뀌므로 페이지마다 다시 셈하면 판이 달라져 끝까지 읽지 못한다.
struct Pages {
    revision: String,
    json: Arc<str>,
    /// 공유 링크를 볼 수 있는 연결에 낸 답인가. 다른 권한의 연결은 이어 읽지 못한다.
    reveal: bool,
    /// 이 판을 읽는 중인 수. 같은 때 온 같은 물음은 같은 판을 함께 읽고, 마지막으로 다 읽은 쪽이 지운다.
    readers: usize,
}

/// 끊긴 읽기가 남긴 답은 이만큼까지만 붙든다.
const PAGED_ANSWERS: usize = 4;

/// 동시에 하나만 셈한다. 내가 온 뒤에 시작한 셈만 받아, 방금 한 지우기·보관이 빠진 답을 받지 않는다.
/// 셈하던 요청이 끊겨도 자리는 셈이 끝날 때까지 셈이 쥔다. 끊고 다시 묻기를 되풀이해도 셈이 겹치지 않는다.
pub(crate) struct Shared<T>(Arc<State<T>>);

struct State<T> {
    clock: AtomicU64,
    waiting: AtomicUsize,
    /// (셈을 시작한 때, 값)
    last: Arc<tokio::sync::Mutex<Option<(u64, T)>>>,
}

impl<T> Default for Shared<T> {
    fn default() -> Self {
        Self(Arc::new(State { clock: AtomicU64::new(0), waiting: AtomicUsize::new(0), last: Default::default() }))
    }
}

impl<T> State<T> {
    /// 자리를 놓은 뒤마다 부른다. 기다리는 요청이 없으면 큰 답을 붙들지 않는다.
    fn tidy(&self) {
        if self.waiting.load(Ordering::SeqCst) == 0
            && let Ok(mut last) = self.last.try_lock()
        {
            *last = None;
        }
    }
}

/// 자리를 기다리는 요청. 기다리다 끊기면 앞 요청이 남긴 답도 치운다.
struct Waiting<T>(Arc<State<T>>);

impl<T> Drop for Waiting<T> {
    fn drop(&mut self) {
        self.0.waiting.fetch_sub(1, Ordering::SeqCst);
        self.0.tidy();
    }
}

impl<T: Clone + Send + 'static> Shared<T> {
    pub(crate) async fn get(&self, compute: impl FnOnce() -> T + Send + 'static) -> Result<T, ErrorBody> {
        let state = self.0.clone();
        let arrived = state.clock.fetch_add(1, Ordering::SeqCst);
        state.waiting.fetch_add(1, Ordering::SeqCst);
        let waiting = Waiting(state.clone());
        let mut last = state.last.clone().lock_owned().await;
        drop(waiting);
        if let Some((started, value)) = last.as_ref()
            && *started > arrived
        {
            let value = value.clone();
            drop(last);
            state.tidy();
            return Ok(value);
        }
        tokio::task::spawn_blocking(move || {
            let started = state.clock.fetch_add(1, Ordering::SeqCst);
            // 셈이 죽어도 앞 답이 남지 않게 먼저 비운다.
            *last = None;
            let value = compute();
            *last = Some((started, value.clone()));
            drop(last);
            state.tidy();
            value
        })
        .await
        .map_err(internal)
    }
}

impl Host {
    /// 파일을 오래 읽거나 `library_ops`를 기다리는 일을 async 일꾼 밖에서 한다.
    pub(crate) async fn library_task<T: Send + 'static>(
        self: &Arc<Self>,
        work: impl FnOnce(&Arc<Host>) -> Result<T, ErrorBody> + Send + 'static,
    ) -> Result<T, ErrorBody> {
        let host = self.clone();
        tokio::task::spawn_blocking(move || work(&host)).await.map_err(internal)?
    }

    pub(crate) async fn library_usage_shared(self: &Arc<Self>) -> Result<FrontResponse, ErrorBody> {
        let host = self.clone();
        self.library_queries.usage.get(move || host.library_usage()).await?
    }

    pub(crate) async fn library_reports_shared(
        self: &Arc<Self>,
        project: Option<String>,
        reveal: bool,
    ) -> Result<FrontResponse, ErrorBody> {
        let reports = if project.is_some() {
            self.library_task(move |h| h.library_reports(project.as_deref(), reveal)).await?
        } else {
            let host = self.clone();
            let shared = self.library_queries.reports[usize::from(reveal)]
                .get(move || host.library_reports(None, reveal).map(Arc::new))
                .await??;
            Arc::unwrap_or_clone(shared)
        };
        Ok(FrontResponse::LibraryReports { reports })
    }

    /// `page`가 있으면 답을 JSON 페이지로 나눈다. CLI 응답은 한 frame을 넘지 못하는데 보고서 목록은 끝없이 는다(t-3504).
    pub(crate) async fn library_paged(
        &self,
        page: Option<JsonPageQuery>,
        reveal: bool,
        label: &'static str,
        answer: impl Future<Output = Result<FrontResponse, ErrorBody>>,
    ) -> Result<FrontResponse, ErrorBody> {
        let Some(page) = page else { return answer.await };
        if let Some(cursor) = page.cursor.as_deref() {
            let revision = cursor.split_once(':').map_or("", |(revision, _)| revision);
            let mut pages = self.library_queries.pages.lock().unwrap();
            let Some(at) = pages.iter().position(|p| p.reveal == reveal && p.revision == revision) else {
                return Err(err(ErrorCode::Conflict, format!("{label}의 이어 읽던 판이 없다. 첫 페이지부터 읽는다")));
            };
            let (json, next) = front::json_page_of(&pages[at].json, revision, Some(cursor), label)?;
            if next.is_none() {
                pages[at].readers -= 1;
                if pages[at].readers == 0 {
                    pages.remove(at);
                }
            }
            return Ok(FrontResponse::JsonPage { json, next });
        }
        let answer = answer.await?;
        let (whole, revision) =
            tokio::task::spawn_blocking(move || front::page_json(&answer, label)).await.map_err(internal)??;
        let (json, next) = front::json_page_of(&whole, &revision, None, label)?;
        if next.is_some() {
            let mut pages = self.library_queries.pages.lock().unwrap();
            if let Some(same) = pages.iter_mut().find(|p| p.reveal == reveal && p.revision == revision) {
                same.readers += 1;
            } else {
                if pages.len() == PAGED_ANSWERS {
                    pages.pop_front();
                }
                pages.push_back(Pages { revision, json: whole.into(), reveal, readers: 1 });
            }
        }
        Ok(FrontResponse::JsonPage { json, next })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::mpsc;

    /// 셈 하나가 도는 동안 온 요청들은 그 셈을 받지 않고, 다음 셈 하나를 함께 받는다.
    #[tokio::test(flavor = "multi_thread", worker_threads = 1)]
    async fn requests_share_only_a_computation_that_started_after_them() {
        let shared = Arc::new(Shared::<u64>::default());
        let runs = Arc::new(AtomicU64::new(0));
        let (started, seen) = tokio::sync::oneshot::channel();
        let (release, held) = mpsc::channel::<()>();
        let first = tokio::spawn({
            let (shared, runs) = (shared.clone(), runs.clone());
            async move {
                shared
                    .get(move || {
                        started.send(()).unwrap();
                        held.recv().unwrap();
                        runs.fetch_add(1, Ordering::SeqCst) + 1
                    })
                    .await
                    .unwrap()
            }
        });
        seen.await.unwrap();
        let later: Vec<_> = (0..3)
            .map(|_| {
                let (shared, runs) = (shared.clone(), runs.clone());
                tokio::spawn(async move { shared.get(move || runs.fetch_add(1, Ordering::SeqCst) + 1).await.unwrap() })
            })
            .collect();
        // 일꾼이 하나뿐이다. 셈이 일꾼을 잡고 있으면 여기까지 오지 못한다.
        while shared.0.waiting.load(Ordering::SeqCst) < 3 {
            tokio::task::yield_now().await;
        }
        release.send(()).unwrap();
        assert_eq!(first.await.unwrap(), 1);
        for request in later {
            assert_eq!(request.await.unwrap(), 2, "뒤에 온 셋은 한 번 셈한 새 값을 나눈다");
        }
        assert_eq!(runs.load(Ordering::SeqCst), 2);
        assert!(shared.0.last.lock().await.is_none(), "기다리는 요청이 없으면 큰 답을 붙들지 않는다");
    }

    /// 앞 요청이 셈하다 끊기거나 panic해도 뒤 요청은 새로 셈해 답을 받는다. 끊긴 셈이 끝나기 전에는 다음 셈을 시작하지 않는다.
    #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
    async fn a_dropped_or_panicked_computation_does_not_strand_the_next_request() {
        let shared = Arc::new(Shared::<u64>::default());
        let running = Arc::new(AtomicUsize::new(0));
        let (started, seen) = tokio::sync::oneshot::channel();
        let (release, held) = mpsc::channel::<()>();
        let first = tokio::spawn({
            let (shared, running) = (shared.clone(), running.clone());
            async move {
                shared
                    .get(move || {
                        running.fetch_add(1, Ordering::SeqCst);
                        started.send(()).unwrap();
                        held.recv().unwrap();
                        running.fetch_sub(1, Ordering::SeqCst);
                        1
                    })
                    .await
            }
        });
        seen.await.unwrap();
        first.abort();
        assert!(first.await.unwrap_err().is_cancelled());
        let request = |value: u64| {
            let (shared, running) = (shared.clone(), running.clone());
            tokio::spawn(async move {
                shared
                    .get(move || {
                        assert_eq!(running.load(Ordering::SeqCst), 0, "끊긴 셈과 겹치지 않는다");
                        value
                    })
                    .await
            })
        };
        let next = request(2);
        let quitter = request(3);
        while shared.0.waiting.load(Ordering::SeqCst) < 2 {
            tokio::task::yield_now().await;
        }
        quitter.abort();
        assert!(quitter.await.unwrap_err().is_cancelled());
        release.send(()).unwrap();
        assert_eq!(next.await.unwrap().unwrap(), 2, "끊긴 요청의 답을 받지 않는다");
        assert!(shared.get(|| panic!("셈이 죽는다")).await.is_err());
        assert_eq!(shared.get(|| 4).await.unwrap(), 4);
        assert_eq!(shared.0.waiting.load(Ordering::SeqCst), 0);
        assert!(shared.0.last.lock().await.is_none());
    }
}
