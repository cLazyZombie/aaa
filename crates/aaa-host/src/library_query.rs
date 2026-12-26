//! 보고서 목록·용량처럼 파일과 원장을 많이 읽는 요청의 자리(t-3499).
//! async 일꾼에서 돌리거나 std 잠금을 기다리면 그 일꾼에 줄 선 다른 요청까지 멈춘다. 그래서 blocking 자리에서 돌리고,
//! 같은 때 온 같은 요청은 한 번만 셈해 나눠 갖는다.
use std::sync::Arc;
use std::sync::atomic::{AtomicU64, AtomicUsize, Ordering};

use aaa_proto::{ErrorBody, FrontResponse, LibraryReport};

use crate::{Host, orch::internal};

type Reports = Result<Arc<Vec<LibraryReport>>, ErrorBody>;

#[derive(Default)]
pub(crate) struct Queries {
    usage: Shared<Result<FrontResponse, ErrorBody>>,
    /// 공유 링크를 뺀 목록과 넣은 목록
    reports: [Shared<Reports>; 2],
}

/// 동시에 하나만 셈한다. 내가 온 뒤에 시작한 셈만 받아, 방금 한 지우기·보관이 빠진 답을 받지 않는다.
pub(crate) struct Shared<T> {
    clock: AtomicU64,
    waiting: AtomicUsize,
    /// (셈을 시작한 때, 값). 기다리는 요청이 없으면 비운다.
    last: tokio::sync::Mutex<Option<(u64, T)>>,
}

impl<T> Default for Shared<T> {
    fn default() -> Self {
        Self { clock: AtomicU64::new(0), waiting: AtomicUsize::new(0), last: tokio::sync::Mutex::new(None) }
    }
}

struct Waiting<'a>(&'a AtomicUsize);

impl Drop for Waiting<'_> {
    fn drop(&mut self) {
        self.0.fetch_sub(1, Ordering::SeqCst);
    }
}

impl<T: Clone + Send + 'static> Shared<T> {
    pub(crate) async fn get(&self, compute: impl FnOnce() -> T + Send + 'static) -> Result<T, ErrorBody> {
        let arrived = self.clock.fetch_add(1, Ordering::SeqCst);
        self.waiting.fetch_add(1, Ordering::SeqCst);
        let waiting = Waiting(&self.waiting);
        let mut last = self.last.lock().await;
        drop(waiting);
        let value = match last.as_ref() {
            Some((started, value)) if *started > arrived => value.clone(),
            _ => {
                let started = self.clock.fetch_add(1, Ordering::SeqCst);
                let value = tokio::task::spawn_blocking(compute).await.map_err(internal)?;
                *last = Some((started, value.clone()));
                value
            }
        };
        if self.waiting.load(Ordering::SeqCst) == 0 {
            *last = None;
        }
        Ok(value)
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
        while shared.waiting.load(Ordering::SeqCst) < 3 {
            tokio::task::yield_now().await;
        }
        release.send(()).unwrap();
        assert_eq!(first.await.unwrap(), 1);
        for request in later {
            assert_eq!(request.await.unwrap(), 2, "뒤에 온 셋은 한 번 셈한 새 값을 나눈다");
        }
        assert_eq!(runs.load(Ordering::SeqCst), 2);
        assert!(shared.last.lock().await.is_none(), "기다리는 요청이 없으면 큰 답을 붙들지 않는다");
    }
}
