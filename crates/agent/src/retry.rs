use std::time::Duration;

use crate::{AgentError, AgentErrorKind};

/// Classification port parameterized by the caller's typed error.
///
/// Provider adapters can classify their native errors directly; the agent core does not
/// require them to encode transport metadata in display strings.
pub trait RetryErrorClassifier<E: ?Sized>: std::fmt::Debug + Send + Sync {
    fn is_retryable(&self, error: &E) -> bool;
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
        RetryDecision::Retry(RetrySchedule {
            attempt,
            max_retries: self.max_retries,
            delay: self.delay(attempt),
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
    use super::*;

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
