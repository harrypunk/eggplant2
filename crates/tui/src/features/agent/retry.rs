use std::{sync::Arc, time::Duration};

use eggplant_agent::{
    CancellationToken, RetryExecutor, RetryPolicy, RetryWaitFuture, RetryWaitOutcome, RetryWaiter,
};

/// Tokio timer adapter for the provider-neutral retry executor.
#[derive(Debug)]
pub(super) struct TokioRetryWaiter;

pub(crate) fn retry_executor(policy: RetryPolicy) -> Arc<RetryExecutor> {
    Arc::new(RetryExecutor::new(policy, Arc::new(TokioRetryWaiter)))
}

impl RetryWaiter for TokioRetryWaiter {
    fn wait(&self, delay: Duration, cancellation: CancellationToken) -> RetryWaitFuture<'_> {
        Box::pin(async move {
            if cancellation.is_cancelled() {
                return RetryWaitOutcome::Cancelled;
            }
            let sleep = tokio::time::sleep(delay);
            tokio::pin!(sleep);
            tokio::select! {
                _ = &mut sleep => RetryWaitOutcome::Elapsed,
                _ = cancellation.wait_cancelled() => RetryWaitOutcome::Cancelled,
            }
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[tokio::test]
    async fn cancellation_interrupts_a_pending_timer() {
        let waiter = TokioRetryWaiter;
        let cancellation = CancellationToken::default();
        let waiting = tokio::spawn({
            let cancellation = cancellation.clone();
            async move { waiter.wait(Duration::from_secs(60), cancellation).await }
        });
        tokio::task::yield_now().await;
        assert!(!waiting.is_finished());

        cancellation.cancel();

        let outcome = tokio::time::timeout(Duration::from_secs(1), waiting)
            .await
            .unwrap()
            .unwrap();
        assert_eq!(outcome, RetryWaitOutcome::Cancelled);
    }
}
