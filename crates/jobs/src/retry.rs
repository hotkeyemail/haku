//! The retry policy of Submission delivery, whichever adapter carries it.

use std::time::Duration;

use haku_contract::DEFAULT_MAX_RETRY_WINDOW_DAYS;

/// RFC 5321 §4.5.4.1 asks for at least 30 minutes before the first retry.
const FIRST_DELAY: Duration = Duration::from_mins(30);
/// Keeps a recovered destination waiting no longer than this for its mail.
const MAX_DELAY: Duration = Duration::from_hours(4);
/// The Relay frees capacity as soon as one of its attempts ends.
const SATURATION_DELAY: Duration = Duration::from_mins(1);

/// When a Submission is tried again and when Haku stops trying.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct RetryPolicy {
    /// Wait after the first failed attempt, and after a batch that was not ready to start.
    pub first_delay: Duration,
    /// Longest wait between two attempts.
    pub max_delay: Duration,
    /// Brief wait after the Relay was saturated and started no attempt.
    pub saturation_delay: Duration,
    /// No attempt starts this long after submission.
    pub window: Duration,
}

impl Default for RetryPolicy {
    fn default() -> Self {
        Self {
            first_delay: FIRST_DELAY,
            max_delay: MAX_DELAY,
            saturation_delay: SATURATION_DELAY,
            window: Duration::from_hours(24) * DEFAULT_MAX_RETRY_WINDOW_DAYS,
        }
    }
}

impl RetryPolicy {
    /// The wait that follows the given number of failed attempts, doubling up to the cap.
    #[must_use]
    pub fn delay_after(&self, failed_attempts: u32) -> Duration {
        let doublings = failed_attempts.saturating_sub(1);
        let factor = 1_u32.checked_shl(doublings).unwrap_or(u32::MAX);
        self.first_delay.saturating_mul(factor).min(self.max_delay)
    }
}

#[cfg(test)]
mod tests {
    use super::RetryPolicy;

    #[test]
    fn the_wait_stays_at_the_cap_however_many_attempts_failed() {
        let policy = RetryPolicy::default();
        for failed_attempts in [5, 32, 33, 1_000, u32::MAX] {
            assert_eq!(policy.delay_after(failed_attempts), policy.max_delay);
        }
    }
}
