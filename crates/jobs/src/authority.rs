//! Worker's local authority over one claim, and the renewal that keeps it.

use std::{
    future::Future,
    pin::pin,
    sync::{
        Mutex, PoisonError,
        atomic::{AtomicBool, Ordering},
    },
    time::Duration,
};

use tokio::time::{Instant, MissedTickBehavior};
use tokio_util::sync::CancellationToken;

use crate::test_send::CLAIM_SECONDS;

/// Four renewals fit in one claim, so a few can fail without losing it.
const RENEW_INTERVAL: Duration = Duration::from_secs(30);
/// Stops Worker before PostgreSQL does, leaving time for remote I/O to observe the cancellation.
const SAFETY_MARGIN: Duration = Duration::from_secs(10);
const LOCAL_CLAIM_DURATION: Duration = Duration::from_secs(CLAIM_SECONDS - SAFETY_MARGIN.as_secs());

/// The authority to deliver for one claim. It ends once and never comes back.
#[derive(Debug)]
pub struct ClaimAuthority {
    requested_at: Instant,
    deadline: Mutex<Instant>,
    cancellation: CancellationToken,
    crossed_handoff: AtomicBool,
}

impl ClaimAuthority {
    /// `requested_at` is the monotonic time just before the claim request was sent.
    #[must_use]
    pub fn new(requested_at: Instant) -> Self {
        Self {
            requested_at,
            deadline: Mutex::new(requested_at + LOCAL_CLAIM_DURATION),
            cancellation: CancellationToken::new(),
            crossed_handoff: AtomicBool::new(false),
        }
    }

    /// Whether new delivery work may still start.
    #[must_use]
    pub fn has_authority(&self) -> bool {
        !self.cancellation.is_cancelled() && Instant::now() < self.deadline()
    }

    /// Cancelled when authority ends, to stop a transfer short of the handoff boundary.
    #[must_use]
    pub fn cancellation(&self) -> &CancellationToken {
        &self.cancellation
    }

    /// Whether Worker was allowed to release the bytes that complete a handoff.
    #[must_use]
    pub fn crossed_handoff(&self) -> bool {
        self.crossed_handoff.load(Ordering::Relaxed)
    }

    /// Records a possible handoff and says whether the bytes may leave. Authority is needed
    /// both to start the record and after it is confirmed.
    pub async fn authorize_handoff(&self, record: impl Future<Output = bool>) -> bool {
        let allowed = self.has_authority() && record.await && self.has_authority();
        if allowed {
            self.crossed_handoff.store(true, Ordering::Relaxed);
        }
        allowed
    }

    /// Runs `work`, renewing the claim beside it so that slow delivery I/O cannot delay a
    /// renewal. `renew` answers `false` when the registry definitely rejects the claim, and an
    /// error when it could not say. Once authority ends, `hold` signals cancellation and awaits
    /// the work.
    pub async fn hold<T, E, R>(&self, renew: impl FnMut() -> R, work: impl Future<Output = T>) -> T
    where
        R: Future<Output = Result<bool, E>>,
    {
        let mut renewals = pin!(self.renew_while_held(renew));
        let mut work = pin!(work);
        tokio::select! {
            biased;
            () = &mut renewals => work.await,
            outcome = &mut work => outcome,
        }
    }

    /// Runs a pre-handoff checkpoint within the last acknowledged deadline after `hold` returns.
    /// A checkpoint already committed by the registry can outlive its acknowledgement.
    pub async fn checkpoint_while_live<T>(&self, checkpoint: impl Future<Output = T>) -> Option<T> {
        if !self.has_authority() {
            return None;
        }
        tokio::select! {
            biased;
            () = tokio::time::sleep_until(self.deadline()) => None,
            result = checkpoint => Some(result),
        }
    }

    /// Returns once authority has ended, after cancelling.
    async fn renew_while_held<E, R>(&self, mut renew: impl FnMut() -> R)
    where
        R: Future<Output = Result<bool, E>>,
    {
        let mut ticks =
            tokio::time::interval_at(self.requested_at + RENEW_INTERVAL, RENEW_INTERVAL);
        ticks.set_missed_tick_behavior(MissedTickBehavior::Skip);
        loop {
            let deadline = self.deadline();
            tokio::select! {
                biased;
                () = tokio::time::sleep_until(deadline) => break,
                _ = ticks.tick() => {}
            }
            let sent_at = Instant::now();
            // A request left unanswered must not use up the time for the next one.
            let give_up_at = deadline.min(sent_at + RENEW_INTERVAL);
            let answer = tokio::time::timeout_at(give_up_at, renew()).await;
            if Instant::now() >= deadline {
                break;
            }
            match answer {
                Ok(Ok(true)) => self.set_deadline(sent_at + LOCAL_CLAIM_DURATION),
                Ok(Ok(false)) => break,
                // The previous deadline stays in force.
                Ok(Err(_)) | Err(_) => {}
            }
        }
        self.cancellation.cancel();
    }

    fn deadline(&self) -> Instant {
        *self.deadline.lock().unwrap_or_else(PoisonError::into_inner)
    }

    fn set_deadline(&self, deadline: Instant) {
        *self.deadline.lock().unwrap_or_else(PoisonError::into_inner) = deadline;
    }
}
