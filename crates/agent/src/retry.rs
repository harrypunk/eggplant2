use std::{future::Future, pin::Pin, sync::Arc, time::Duration};

use crate::{AgentError, AgentErrorKind, CancellationToken};

/// Classification port parameterized by the caller's typed error.
///
/// Provider adapters can classify their native errors directly; the agent core does not
/// require them to encode transport metadata in display strings.
pub trait RetryErrorClassifier<E: ?Sized>: std::fmt::Debug + Send + Sync {
    fn is_retryable(&self, error: &E) -> bool;

    fn retry_after(&self, _error: &E) -> Option<Duration> {
        None
    }
}

/// Default core classification using structured error metadata only.
#[derive(Debug, Default)]
pub struct StructuredErrorClassifier;

impl RetryErrorClassifier<AgentError> for StructuredErrorClassifier {
    fn is_retryable(&self, error: &AgentError) -> bool {
        if let Some(retryable) = error.retry_hint() {
            return retryable;
        }
        if matches!(
            error.provider_code(),
            Some("insufficient_quota" | "quota_exceeded")
        ) {
            return false;
        }
        match error.kind() {
            AgentErrorKind::Transport | AgentErrorKind::IncompleteStream => true,
            AgentErrorKind::Http { status } => matches!(status, 408 | 409 | 429) || status >= 500,
            AgentErrorKind::Configuration
            | AgentErrorKind::InvalidResponse
            | AgentErrorKind::Provider => false,
        }
    }

    fn retry_after(&self, error: &AgentError) -> Option<Duration> {
        error.retry_after()
    }
}

/// Bounded session-level retry policy. Delay calculation is pure; sleeping and
/// cancellation belong to the execution adapter.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct RetryPolicy {
    pub enabled: bool,
    pub max_retries: usize,
    pub base_delay: Duration,
    pub max_delay: Duration,
}

impl Default for RetryPolicy {
    fn default() -> Self {
        Self {
            enabled: true,
            max_retries: 3,
            base_delay: Duration::from_secs(2),
            max_delay: Duration::from_secs(60),
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct RetrySchedule {
    pub attempt: usize,
    pub max_retries: usize,
    pub delay: Duration,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum RetryDecision {
    Stop,
    Retry(RetrySchedule),
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum RetryWaitOutcome {
    Elapsed,
    Cancelled,
}

pub type RetryWaitFuture<'a> = Pin<Box<dyn Future<Output = RetryWaitOutcome> + Send + 'a>>;

/// Interruptible delay port supplied by the asynchronous runtime adapter.
pub trait RetryWaiter: std::fmt::Debug + Send + Sync {
    fn wait(&self, delay: Duration, cancellation: CancellationToken) -> RetryWaitFuture<'_>;
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum RetryOutcome<T, E> {
    Success(T),
    Failure(E),
    Cancelled,
}

/// Runs typed operations through an injected classifier and interruptible waiter.
///
/// The policy owns retry budget/backoff, the classifier owns error semantics, and the
/// waiter owns runtime timers. This executor never sleeps or classifies errors directly.
#[derive(Debug)]
pub struct RetryExecutor {
    policy: RetryPolicy,
    waiter: Arc<dyn RetryWaiter>,
}

impl RetryExecutor {
    pub fn new(policy: RetryPolicy, waiter: Arc<dyn RetryWaiter>) -> Self {
        Self { policy, waiter }
    }

    pub async fn execute<T, E, F, Fut, O>(
        &self,
        mut operation: F,
        classifier: &dyn RetryErrorClassifier<E>,
        cancellation: CancellationToken,
        mut on_retry: O,
    ) -> RetryOutcome<T, E>
    where
        F: FnMut() -> Fut,
        Fut: Future<Output = Result<T, E>>,
        O: FnMut(RetrySchedule),
    {
        let mut retry_attempt = 0;
        loop {
            if cancellation.is_cancelled() {
                return RetryOutcome::Cancelled;
            }

            let error = match operation().await {
                _ if cancellation.is_cancelled() => return RetryOutcome::Cancelled,
                Ok(value) => return RetryOutcome::Success(value),
                Err(error) => error,
            };

            let schedule = match self.policy.decide(retry_attempt, &error, classifier) {
                RetryDecision::Stop => return RetryOutcome::Failure(error),
                RetryDecision::Retry(schedule) => schedule,
            };
            retry_attempt = schedule.attempt;
            on_retry(schedule);

            if self.waiter.wait(schedule.delay, cancellation.clone()).await
                == RetryWaitOutcome::Cancelled
            {
                return RetryOutcome::Cancelled;
            }
        }
    }
}

impl RetryPolicy {
    /// Decide after a failed attempt. `retry_attempt` is the number of retries
    /// already scheduled, so zero represents failure of the initial request.
    pub fn decide<E: ?Sized>(
        &self,
        retry_attempt: usize,
        error: &E,
        classifier: &dyn RetryErrorClassifier<E>,
    ) -> RetryDecision {
        if !self.enabled || retry_attempt >= self.max_retries || !classifier.is_retryable(error) {
            return RetryDecision::Stop;
        }
        let attempt = retry_attempt + 1;
        let delay = classifier
            .retry_after(error)
            .unwrap_or_else(|| self.delay(attempt))
            .min(self.max_delay);
        RetryDecision::Retry(RetrySchedule {
            attempt,
            max_retries: self.max_retries,
            delay,
        })
    }

    fn delay(&self, attempt: usize) -> Duration {
        let exponent = u32::try_from(attempt.saturating_sub(1)).unwrap_or(u32::MAX);
        let multiplier = 1u32.checked_shl(exponent).unwrap_or(u32::MAX);
        self.base_delay
            .saturating_mul(multiplier)
            .min(self.max_delay)
    }
}

#[cfg(test)]
mod tests {
    use std::{
        cell::{Cell, RefCell},
        sync::Mutex,
    };

    use super::*;

    #[derive(Debug)]
    struct RecordingWaiter {
        outcome: RetryWaitOutcome,
        delays: Mutex<Vec<Duration>>,
    }

    impl RetryWaiter for RecordingWaiter {
        fn wait(&self, delay: Duration, _cancellation: CancellationToken) -> RetryWaitFuture<'_> {
            self.delays.lock().unwrap().push(delay);
            let outcome = self.outcome;
            Box::pin(async move { outcome })
        }
    }

    fn executor(
        max_retries: usize,
        wait_outcome: RetryWaitOutcome,
    ) -> (RetryExecutor, Arc<RecordingWaiter>) {
        let waiter = Arc::new(RecordingWaiter {
            outcome: wait_outcome,
            delays: Mutex::new(Vec::new()),
        });
        let policy = RetryPolicy {
            max_retries,
            base_delay: Duration::ZERO,
            max_delay: Duration::ZERO,
            ..RetryPolicy::default()
        };
        (RetryExecutor::new(policy, waiter.clone()), waiter)
    }

    #[test]
    fn default_policy_follows_pi_backoff_and_budget() {
        let policy = RetryPolicy::default();
        let classifier = StructuredErrorClassifier;
        let failure = AgentError::http(503, "service unavailable");

        let expected = [(1, 2), (2, 4), (3, 8)];
        for (previous, (attempt, seconds)) in (0..).zip(expected) {
            assert_eq!(
                policy.decide(previous, &failure, &classifier),
                RetryDecision::Retry(RetrySchedule {
                    attempt,
                    max_retries: 3,
                    delay: Duration::from_secs(seconds),
                })
            );
        }
        assert_eq!(policy.decide(3, &failure, &classifier), RetryDecision::Stop);
    }

    #[test]
    fn delay_is_capped_without_overflow() {
        let policy = RetryPolicy {
            max_retries: 10,
            ..RetryPolicy::default()
        };
        let failure = AgentError::transport("transport error");

        assert_eq!(
            policy.decide(5, &failure, &StructuredErrorClassifier),
            RetryDecision::Retry(RetrySchedule {
                attempt: 6,
                max_retries: 10,
                delay: Duration::from_secs(60),
            })
        );
    }

    #[test]
    fn provider_requested_delay_is_used_and_capped() {
        let policy = RetryPolicy::default();
        let classifier = StructuredErrorClassifier;
        let retry = AgentError::http(429, "rate limited")
            .with_retry_after(Some(Duration::from_millis(2500)));
        assert_eq!(
            policy.decide(0, &retry, &classifier),
            RetryDecision::Retry(RetrySchedule {
                attempt: 1,
                max_retries: 3,
                delay: Duration::from_millis(2500),
            })
        );

        let retry = retry.with_retry_after(Some(Duration::from_secs(120)));
        assert_eq!(
            policy.decide(0, &retry, &classifier),
            RetryDecision::Retry(RetrySchedule {
                attempt: 1,
                max_retries: 3,
                delay: Duration::from_secs(60),
            })
        );
    }

    #[test]
    fn structured_status_and_transport_metadata_drive_classification() {
        let classifier = StructuredErrorClassifier;
        for failure in [
            AgentError::transport("opaque transport failure"),
            AgentError::incomplete_stream("stream ended"),
            AgentError::http(408, "request timeout"),
            AgentError::http(409, "conflict"),
            AgentError::http(429, "rate limited"),
            AgentError::http(503, "service unavailable"),
        ] {
            assert!(classifier.is_retryable(&failure), "{failure}");
        }

        for failure in [
            AgentError::configuration("missing key"),
            AgentError::invalid_response("invalid JSON"),
            AgentError::provider("503 in display text alone is not metadata"),
            AgentError::http(400, "bad request"),
            AgentError::http(401, "unauthorized"),
            AgentError::http(429, "quota").with_provider_code("insufficient_quota"),
        ] {
            assert!(!classifier.is_retryable(&failure), "{failure}");
        }
    }

    #[test]
    fn explicit_provider_retry_hint_overrides_status_classification() {
        let classifier = StructuredErrorClassifier;
        assert!(
            classifier.is_retryable(&AgentError::http(400, "retry").with_retry_hint(Some(true)))
        );
        assert!(
            !classifier.is_retryable(&AgentError::http(503, "stop").with_retry_hint(Some(false)))
        );
    }

    #[test]
    fn policy_accepts_provider_native_error_types() {
        #[derive(Debug)]
        struct NativeFailure {
            temporary: bool,
        }

        #[derive(Debug)]
        struct NativeClassifier;

        impl RetryErrorClassifier<NativeFailure> for NativeClassifier {
            fn is_retryable(&self, error: &NativeFailure) -> bool {
                error.temporary
            }
        }

        let temporary = NativeFailure { temporary: true };
        let permanent = NativeFailure { temporary: false };
        assert!(matches!(
            RetryPolicy::default().decide(0, &temporary, &NativeClassifier),
            RetryDecision::Retry(_)
        ));
        assert_eq!(
            RetryPolicy::default().decide(0, &permanent, &NativeClassifier),
            RetryDecision::Stop
        );
    }

    #[tokio::test]
    async fn executor_retries_transient_failures_until_success() {
        let (executor, waiter) = executor(3, RetryWaitOutcome::Elapsed);
        let attempts = Cell::new(0);
        let scheduled = RefCell::new(Vec::new());

        let outcome = executor
            .execute(
                || {
                    let attempt = attempts.get() + 1;
                    attempts.set(attempt);
                    async move {
                        match attempt {
                            1 | 2 => Err(AgentError::http(503, "service unavailable")),
                            _ => Ok("done"),
                        }
                    }
                },
                &StructuredErrorClassifier,
                CancellationToken::default(),
                |schedule| scheduled.borrow_mut().push(schedule),
            )
            .await;

        assert_eq!(outcome, RetryOutcome::Success("done"));
        assert_eq!(attempts.get(), 3);
        assert_eq!(
            *waiter.delays.lock().unwrap(),
            vec![Duration::ZERO, Duration::ZERO]
        );
        assert_eq!(
            *scheduled.borrow(),
            vec![
                RetrySchedule {
                    attempt: 1,
                    max_retries: 3,
                    delay: Duration::ZERO,
                },
                RetrySchedule {
                    attempt: 2,
                    max_retries: 3,
                    delay: Duration::ZERO,
                },
            ]
        );
    }

    #[tokio::test]
    async fn executor_fails_fast_on_non_retryable_errors() {
        let (executor, waiter) = executor(3, RetryWaitOutcome::Elapsed);
        let attempts = Cell::new(0);

        let outcome = executor
            .execute(
                || {
                    attempts.set(attempts.get() + 1);
                    async { Err::<(), _>(AgentError::http(400, "bad request")) }
                },
                &StructuredErrorClassifier,
                CancellationToken::default(),
                |_| {},
            )
            .await;

        assert!(
            matches!(outcome, RetryOutcome::Failure(error) if error.kind() == AgentErrorKind::Http { status: 400 })
        );
        assert_eq!(attempts.get(), 1);
        assert!(waiter.delays.lock().unwrap().is_empty());
    }

    #[tokio::test]
    async fn executor_returns_the_last_error_when_budget_is_exhausted() {
        let (executor, waiter) = executor(2, RetryWaitOutcome::Elapsed);
        let attempts = Cell::new(0);

        let outcome = executor
            .execute(
                || {
                    attempts.set(attempts.get() + 1);
                    async { Err::<(), _>(AgentError::http(503, "service unavailable")) }
                },
                &StructuredErrorClassifier,
                CancellationToken::default(),
                |_| {},
            )
            .await;

        assert!(
            matches!(outcome, RetryOutcome::Failure(error) if error.kind() == AgentErrorKind::Http { status: 503 })
        );
        assert_eq!(attempts.get(), 3);
        assert_eq!(waiter.delays.lock().unwrap().len(), 2);
    }

    #[tokio::test]
    async fn cancellation_during_backoff_stops_without_another_attempt() {
        let (executor, waiter) = executor(3, RetryWaitOutcome::Cancelled);
        let attempts = Cell::new(0);

        let outcome = executor
            .execute(
                || {
                    attempts.set(attempts.get() + 1);
                    async { Err::<(), _>(AgentError::http(503, "service unavailable")) }
                },
                &StructuredErrorClassifier,
                CancellationToken::default(),
                |_| {},
            )
            .await;

        assert_eq!(outcome, RetryOutcome::Cancelled);
        assert_eq!(attempts.get(), 1);
        assert_eq!(waiter.delays.lock().unwrap().len(), 1);
    }

    #[tokio::test]
    async fn cancellation_before_start_never_runs_or_waits() {
        let (executor, waiter) = executor(3, RetryWaitOutcome::Elapsed);
        let attempts = Cell::new(0);
        let cancellation = CancellationToken::default();
        cancellation.cancel();

        let outcome = executor
            .execute(
                || {
                    attempts.set(attempts.get() + 1);
                    async { Ok::<(), AgentError>(()) }
                },
                &StructuredErrorClassifier,
                cancellation,
                |_| {},
            )
            .await;

        assert_eq!(outcome, RetryOutcome::Cancelled);
        assert_eq!(attempts.get(), 0);
        assert!(waiter.delays.lock().unwrap().is_empty());
    }

    #[test]
    fn disabled_policy_does_not_consult_the_classifier() {
        #[derive(Debug)]
        struct UnexpectedClassification;

        impl RetryErrorClassifier<AgentError> for UnexpectedClassification {
            fn is_retryable(&self, _error: &AgentError) -> bool {
                panic!("disabled policy must not classify errors")
            }
        }

        let policy = RetryPolicy {
            enabled: false,
            ..RetryPolicy::default()
        };
        assert_eq!(
            policy.decide(
                0,
                &AgentError::http(503, "service unavailable"),
                &UnexpectedClassification,
            ),
            RetryDecision::Stop
        );
    }
}
