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
    use std::{future::pending, time::Duration};
    use tokio::io::AsyncWriteExt;
    use tokio::sync::{oneshot, watch};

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
        let trace = runner.timeline.snapshot(false);
        assert_eq!(trace.elapsed_ms, 600_000);
        assert_eq!(trace.last_completed, Some(ReviewStage::StartHarness));
        assert_eq!(
            trace.stages,
            [
                ReviewStageTime { stage: ReviewStage::PrepareCandidate, elapsed_ms: 230 },
                ReviewStageTime { stage: ReviewStage::StartHarness, elapsed_ms: 120 },
                ReviewStageTime { stage: ReviewStage::SendInput, elapsed_ms: 599_650 },
            ]
        );
        assert!(!trace.output_received);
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
