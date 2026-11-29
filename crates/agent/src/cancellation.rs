use std::{
    future::Future,
    pin::Pin,
    sync::{
        Arc, Mutex,
        atomic::{AtomicBool, Ordering},
    },
    task::{Context, Poll, Waker},
};

#[derive(Debug, Default)]
struct CancellationState {
    cancelled: AtomicBool,
    waiters: Mutex<Vec<Waker>>,
}

impl CancellationState {
    fn waiters(&self) -> std::sync::MutexGuard<'_, Vec<Waker>> {
        self.waiters
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
    }
}

#[derive(Debug, Clone, Default)]
pub struct CancellationToken(Arc<CancellationState>);

impl CancellationToken {
    pub fn cancel(&self) {
        if !self.0.cancelled.swap(true, Ordering::AcqRel) {
            let waiters = self.0.waiters().drain(..).collect::<Vec<_>>();
            waiters.into_iter().for_each(|waiter| waiter.wake());
        }
    }

    pub fn is_cancelled(&self) -> bool {
        self.0.cancelled.load(Ordering::Acquire)
    }

    /// Completes when cancellation occurs, without depending on an async runtime.
    pub fn wait_cancelled(&self) -> CancellationWait {
        CancellationWait {
            token: self.clone(),
        }
    }
}

/// Future returned by [`CancellationToken::wait_cancelled`].
#[derive(Debug)]
pub struct CancellationWait {
    token: CancellationToken,
}

impl Future for CancellationWait {
    type Output = ();

    fn poll(self: Pin<&mut Self>, context: &mut Context<'_>) -> Poll<Self::Output> {
        if self.token.is_cancelled() {
            return Poll::Ready(());
        }
        {
            let mut waiters = self.token.0.waiters();
            if !waiters
                .iter()
                .any(|waiter| waiter.will_wake(context.waker()))
            {
                waiters.push(context.waker().clone());
            }
        }
        if self.token.is_cancelled() {
            Poll::Ready(())
        } else {
            Poll::Pending
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[tokio::test]
    async fn wait_completes_immediately_when_already_cancelled() {
        let token = CancellationToken::default();
        token.cancel();
        token.wait_cancelled().await;
    }

    #[tokio::test]
    async fn wait_is_woken_by_cancellation() {
        let token = CancellationToken::default();
        let waiting = tokio::spawn({
            let token = token.clone();
            async move { token.wait_cancelled().await }
        });
        tokio::task::yield_now().await;
        assert!(!waiting.is_finished());

        token.cancel();

        waiting.await.unwrap();
    }
}
