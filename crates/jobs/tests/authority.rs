//! Exercises Worker's local authority over a claim with the clock and the registry's answers
//! scripted. The runtime's clock is paused, so each wait takes no real time.

use std::{cell::RefCell, time::Duration};

use haku_jobs::authority::ClaimAuthority;
use tokio::time::{Instant, sleep};

const SECOND: Duration = Duration::from_secs(1);

/// How the registry answers one renewal request.
#[derive(Clone, Copy)]
enum Answer {
    Renewed,
    Rejected,
    Unreachable,
    /// Renewed, but the reply takes this many seconds to arrive.
    RenewedAfter(u32),
    Silent,
}

/// The seconds at which renewals were requested and authority ended, with the work cancelled
/// then or left running for `limit` seconds.
async fn held(answers: &[Answer], limit: u32) -> (Vec<u64>, Option<u64>) {
    let start = Instant::now();
    let authority = ClaimAuthority::new(start);
    let requested = RefCell::new(Vec::new());
    let mut answers = answers.iter().copied();
    let cancelled_at = authority
        .hold(
            || {
                requested.borrow_mut().push(start.elapsed().as_secs());
                reply(answers.next().unwrap_or(Answer::Unreachable))
            },
            async {
                tokio::select! {
                    () = authority.cancellation().cancelled() => Some(start.elapsed().as_secs()),
                    () = sleep(limit * SECOND) => None,
                }
            },
        )
        .await;
    assert_eq!(authority.has_authority(), cancelled_at.is_none());
    (requested.into_inner(), cancelled_at)
}

async fn reply(answer: Answer) -> Result<bool, ()> {
    match answer {
        Answer::Renewed => Ok(true),
        Answer::Rejected => Ok(false),
        Answer::Unreachable => Err(()),
        Answer::RenewedAfter(seconds) => {
            sleep(seconds * SECOND).await;
            Ok(true)
        }
        Answer::Silent => std::future::pending().await,
    }
}

#[tokio::test(start_paused = true)]
async fn renewals_every_30_seconds_keep_a_long_delivery_going() {
    let (requested, cancelled_at) = held(&[Answer::Renewed; 20], 600).await;
    assert_eq!(cancelled_at, None);
    assert_eq!(requested[..4], [30, 60, 90, 120]);
}

#[tokio::test(start_paused = true)]
async fn temporary_errors_leave_the_deadline_from_the_claim_in_force() {
    // 120 seconds of claim less the 10 second margin, however many renewals fail.
    let (requested, cancelled_at) = held(&[], 600).await;
    assert_eq!(requested, [30, 60, 90]);
    assert_eq!(cancelled_at, Some(110));
}

#[tokio::test(start_paused = true)]
async fn the_deadline_counts_from_the_request_that_was_acknowledged() {
    let (_, cancelled_at) = held(&[Answer::RenewedAfter(20)], 600).await;
    assert_eq!(cancelled_at, Some(30 + 110));
}

#[tokio::test(start_paused = true)]
async fn a_rejected_renewal_cancels_the_work_at_once() {
    let (requested, cancelled_at) = held(&[Answer::Renewed, Answer::Rejected], 600).await;
    assert_eq!(requested, [30, 60]);
    assert_eq!(cancelled_at, Some(60));
}

#[tokio::test(start_paused = true)]
async fn an_unanswered_renewal_does_not_stop_the_next_one() {
    let (requested, cancelled_at) = held(&[Answer::Silent, Answer::Renewed], 150).await;
    assert_eq!(requested[..2], [30, 60]);
    assert_eq!(cancelled_at, None);
}

#[tokio::test(start_paused = true)]
async fn a_renewal_answered_after_the_deadline_does_not_restart_the_work() {
    let (requested, cancelled_at) = held(
        &[
            Answer::Unreachable,
            Answer::Unreachable,
            Answer::RenewedAfter(25),
            Answer::Renewed,
        ],
        600,
    )
    .await;
    assert_eq!(requested, [30, 60, 90]);
    assert_eq!(cancelled_at, Some(110));
}

#[tokio::test(start_paused = true)]
async fn the_handoff_needs_authority_before_and_after_it_is_recorded() {
    let authority = ClaimAuthority::new(Instant::now());
    // The record committed, but only after the deadline had passed.
    let allowed = authority
        .authorize_handoff(async {
            sleep(111 * SECOND).await;
            true
        })
        .await;
    assert!(!allowed);
    assert!(!authority.crossed_handoff());
    // Without authority there is nothing to record.
    let mut recorded = false;
    assert!(
        !authority
            .authorize_handoff(async {
                recorded = true;
                true
            })
            .await
    );
    assert!(!recorded);

    let live = ClaimAuthority::new(Instant::now());
    assert!(!live.authorize_handoff(async { false }).await);
    assert!(!live.crossed_handoff());
    assert!(live.authorize_handoff(async { true }).await);
    assert!(live.crossed_handoff());
}

#[tokio::test(start_paused = true)]
async fn hold_awaits_work_that_ignores_cancellation_without_renewing_again() {
    let start = Instant::now();
    let authority = ClaimAuthority::new(start);
    let requested = RefCell::new(Vec::new());
    let finished = authority
        .hold(
            || {
                requested.borrow_mut().push(start.elapsed().as_secs());
                reply(Answer::Rejected)
            },
            async {
                sleep(120 * SECOND).await;
                assert!(authority.cancellation().is_cancelled());
                assert!(!authority.has_authority());
                start.elapsed()
            },
        )
        .await;
    assert_eq!(finished, 120 * SECOND);
    assert_eq!(requested.into_inner(), [30]);
}

#[tokio::test(start_paused = true)]
async fn a_pre_handoff_checkpoint_cannot_wait_past_the_local_deadline() {
    let authority = ClaimAuthority::new(Instant::now());
    let result = authority
        .checkpoint_while_live(async {
            sleep(120 * SECOND).await;
            true
        })
        .await;
    assert_eq!(result, None);
    assert!(!authority.has_authority());
}
