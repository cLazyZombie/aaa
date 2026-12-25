use aaa_proto::{ReviewStage, ReviewStageTime, ReviewTimeout};
use tokio::time::Instant;

#[derive(Debug)]
pub(super) struct RunTimeout;

impl std::fmt::Display for RunTimeout {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("검수 실행 시간 상한을 넘었다")
    }
}

impl std::error::Error for RunTimeout {}

#[derive(Clone)]
pub(super) struct Timeline {
    started: Instant,
    stage_started: Instant,
    stage: ReviewStage,
    completed: Vec<ReviewStageTime>,
}

impl Timeline {
    pub(super) fn new(started: Instant) -> Self {
        Self { started, stage_started: started, stage: ReviewStage::PrepareCandidate, completed: Vec::new() }
    }

    fn stage_time(&self, now: Instant) -> ReviewStageTime {
        ReviewStageTime { stage: self.stage, elapsed_ms: now.duration_since(self.stage_started).as_millis() as u64 }
    }

    pub(super) fn advance(&mut self, stage: ReviewStage) {
        if self.stage == stage {
            return;
        }
        let now = Instant::now();
        self.completed.push(self.stage_time(now));
        self.stage_started = now;
        self.stage = stage;
    }

    pub(super) fn snapshot(&self, output_received: bool) -> ReviewTimeout {
        let now = Instant::now();
        let last_completed = self.completed.last().map(|time| time.stage);
        let mut stages = self.completed.clone();
        stages.push(self.stage_time(now));
        ReviewTimeout {
            last_completed,
            stages,
            elapsed_ms: now.duration_since(self.started).as_millis() as u64,
            output_received,
            child_exited_at_timeout: None,
            child_exit_confirmed: false,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::review::{Runner, controlled, read_bounded_observed};
    use aaa_proto::{ReviewFinding, ReviewResult, ReviewSeverity};
    use std::{future::pending, time::Duration};
    use tokio::io::AsyncWriteExt;
    use tokio::sync::{oneshot, watch};

    #[tokio::test(start_paused = true)]
    async fn review_finishes_between_ten_and_thirty_minutes() {
        let (_stop, cancel) = watch::channel(false);
        let mut runner = Runner::new(cancel);
        tokio::time::advance(Duration::from_millis(230)).await;
        runner.timeline.advance(ReviewStage::StartHarness);
        tokio::time::advance(Duration::from_millis(120)).await;
        runner.timeline.advance(ReviewStage::SendInput);
        tokio::time::advance(Duration::from_millis(50)).await;
        runner.timeline.advance(ReviewStage::WaitOutput);

        let expected = ReviewResult {
            model: "review-model".into(),
            findings: vec![ReviewFinding {
                path: "src/lib.rs".into(),
                line: 12,
                severity: ReviewSeverity::P2,
                title: "slow review finding".into(),
                evidence: "evidence".into(),
                failure_path: "failure".into(),
                confidence: 0.8,
                verification: "verify".into(),
            }],
        };
        let (tx, rx) = oneshot::channel();
        let remaining = runner.remaining();
        let mut cancel_rx = runner.cancel.clone();
        let work = tokio::spawn(async move {
            controlled(&mut cancel_rx, remaining, async {
                rx.await.map_err(|e| anyhow::anyhow!("검수 결과 채널 종료: {e}"))
            })
            .await
        });
        tokio::time::advance(Duration::from_secs(15 * 60)).await;
        tokio::task::yield_now().await;
        assert!(!work.is_finished(), "10분을 넘긴 15분 시점에 검수가 먼저 끊겼다");
        tx.send(expected.clone()).unwrap();
        let output = work.await.unwrap().unwrap();
        assert_eq!(output, expected);
        assert!(runner.remaining() > Duration::ZERO);
        assert!(runner.remaining() < Duration::from_secs(15 * 60));
    }

    #[tokio::test(start_paused = true)]
    async fn deadline_keeps_completed_and_incomplete_stage_times() {
        let (_stop, cancel) = watch::channel(false);
        let mut runner = Runner::new(cancel);
        tokio::time::advance(Duration::from_millis(230)).await;
        runner.timeline.advance(ReviewStage::StartHarness);
        tokio::time::advance(Duration::from_millis(120)).await;
        runner.timeline.advance(ReviewStage::SendInput);

        let remaining = runner.remaining();
        let error = controlled::<()>(&mut runner.cancel, remaining, pending()).await.unwrap_err();
        assert!(error.is::<RunTimeout>());
        assert_eq!(error.to_string(), "검수 실행 시간 상한을 넘었다");
        let trace = runner.timeline.snapshot(false);
        assert_eq!(trace.elapsed_ms, 1_800_000);
        assert_eq!(trace.last_completed, Some(ReviewStage::StartHarness));
        assert_eq!(
            trace.stages,
            [
                ReviewStageTime { stage: ReviewStage::PrepareCandidate, elapsed_ms: 230 },
                ReviewStageTime { stage: ReviewStage::StartHarness, elapsed_ms: 120 },
                ReviewStageTime { stage: ReviewStage::SendInput, elapsed_ms: 1_799_650 },
            ]
        );
        assert!(!trace.output_received);
    }

    #[cfg(unix)]
    #[tokio::test(start_paused = true)]
    async fn timeout_after_thirty_minutes_reaps_running_child() {
        let (_stop, cancel) = watch::channel(false);
        let mut runner = Runner::new(cancel);
        runner.timeline.advance(ReviewStage::WaitOutput);

        let mut child = tokio::process::Command::new("sleep").arg("60").kill_on_drop(true).spawn().unwrap();
        let mut cancel_rx = runner.cancel.clone();
        let remaining = runner.remaining();
        let answer = controlled::<()>(&mut cancel_rx, remaining, pending()).await;
        assert!(answer.as_ref().is_err_and(|e| e.is::<RunTimeout>()));

        runner.reap(&mut child, &answer).await.unwrap();
        let trace = runner.timeout.expect("시간 초과 기록이 남아야 한다");
        assert_eq!(trace.elapsed_ms, 1_800_000);
        assert_eq!(trace.child_exited_at_timeout, Some(false));
        assert!(trace.child_exit_confirmed);
        assert!(child.try_wait().unwrap().is_some());
    }

    #[tokio::test]
    async fn partial_output_is_observed_before_eof() {
        let (mut writer, reader) = tokio::io::duplex(32);
        let (seen, event) = oneshot::channel();
        writer.write_all(b"partial").await.unwrap();
        let read = read_bounded_observed(reader, 32, || seen.send(()).unwrap());
        tokio::pin!(read);
        tokio::select! {
            event = event => event.unwrap(),
            _ = &mut read => panic!("출력 pipe가 열린 동안 읽기가 끝났다"),
        }
        drop(writer);
        assert_eq!(read.await.unwrap(), b"partial");
    }
}
