//! Edge's cache of which addresses belong to which instance.
//!
//! Compute answers each lookup from PostgreSQL. The cache keeps Edge accepting mail for known
//! addresses while that lookup fails, for up to [`STALE_LIMIT`] after the last answer.

use std::{
    collections::HashMap,
    sync::{Arc, Mutex, PoisonError},
    time::{Duration, Instant},
};

use haku_core::email_address::EmailAddress;
use rustix::process::{Signal, getpid, kill_process};
use tokio::time::sleep;
use uuid::Uuid;

use crate::compute::Compute;

/// How long an answer is used before Edge asks Compute again.
const FRESH_FOR: Duration = Duration::from_mins(1);

/// How long after the last answer Edge still uses it while Compute cannot answer.
const STALE_LIMIT: Duration = Duration::from_hours(1);

/// Backoff after a routing subscription fails.
const RECONNECT_DELAY: Duration = Duration::from_secs(2);

/// Addresses remembered at most, so unknown addresses cannot grow the cache without bound.
const MAX_ENTRIES: usize = 100_000;

/// Sends SIGHUP to this Edge after Compute reports a committed routing change.
pub(crate) async fn signal_routing_changes(compute: Compute) {
    let mut revision = None;
    loop {
        match receive_routing_change(&compute, revision).await {
            Ok(current) => revision = Some(current),
            Err(()) => sleep(RECONNECT_DELAY).await,
        }
    }
}

async fn receive_routing_change(compute: &Compute, previous: Option<Uuid>) -> Result<Uuid, ()> {
    let current = compute.routing_revision(previous).await.map_err(|error| {
        tracing::warn!(event = "routing.subscription_failed", error = %error.without_url(), "routing subscription failed");
    })?;
    if previous != Some(current) {
        kill_process(getpid(), Signal::HUP).map_err(|error| {
            tracing::warn!(event = "routing.signal_failed", %error, "could not signal a routing change");
        })?;
    }
    Ok(current)
}

/// Where mail for an address goes.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(crate) enum Route {
    /// A mail account in this instance.
    Accepted(Uuid),
    /// The domain is routed but has no such mail account.
    UnknownMailAccount,
    /// The domain is not routed, so accepting the mail would relay it.
    NotRouted,
}

/// Looks addresses up through Compute, remembering the answers.
#[derive(Clone, Debug)]
pub(crate) struct Routes {
    compute: Compute,
    cache: Arc<Mutex<Cache>>,
}

impl Routes {
    pub(crate) fn new(compute: Compute) -> Self {
        Self {
            compute,
            cache: Arc::default(),
        }
    }

    pub(crate) const fn compute(&self) -> &Compute {
        &self.compute
    }

    /// Resolves an address; `None` means neither Compute nor the cache can answer.
    pub(crate) async fn resolve(&self, address: &EmailAddress) -> Option<Route> {
        let generation = {
            let cache = self.cache();
            if let Some(route) = cache.fresh(address.as_str(), Instant::now()) {
                return Some(route);
            }
            cache.generation
        };
        if let Some(route) = self.compute.check_recipient(address).await {
            let mut cache = self.cache();
            // The answer may predate a SIGHUP received during the lookup.
            if cache.generation == generation {
                cache.store(address.as_str(), route, Instant::now());
            }
            return Some(route);
        }
        let route = self.cache().stale(address.as_str(), Instant::now());
        if route.is_some() {
            tracing::warn!(
                event = "routing.cached_route_used",
                "routing lookup failed; using a cached route"
            );
        }
        route
    }

    /// Makes every cached answer stale, so the next lookup of each address asks Compute.
    ///
    /// A routing change calls this; stale answers still cover an outage.
    pub(crate) fn refresh(&self) {
        self.cache().expire_all();
    }

    fn cache(&self) -> std::sync::MutexGuard<'_, Cache> {
        // The cache holds no invariant a panic could break.
        self.cache.lock().unwrap_or_else(PoisonError::into_inner)
    }
}

#[derive(Debug, Default)]
struct Cache {
    entries: HashMap<String, Entry>,
    generation: u64,
}

#[derive(Debug)]
struct Entry {
    route: Route,
    answered_at: Instant,
    generation: u64,
}

impl Cache {
    fn fresh(&self, address: &str, now: Instant) -> Option<Route> {
        self.entries
            .get(address)
            .filter(|entry| {
                entry.generation == self.generation
                    && now.duration_since(entry.answered_at) < FRESH_FOR
            })
            .map(|entry| entry.route)
    }

    fn stale(&self, address: &str, now: Instant) -> Option<Route> {
        self.entries
            .get(address)
            .filter(|entry| now.duration_since(entry.answered_at) < STALE_LIMIT)
            .map(|entry| entry.route)
    }

    fn store(&mut self, address: &str, route: Route, now: Instant) {
        if self.entries.len() >= MAX_ENTRIES && !self.entries.contains_key(address) {
            self.entries
                .retain(|_, entry| now.duration_since(entry.answered_at) < STALE_LIMIT);
            if self.entries.len() >= MAX_ENTRIES {
                return;
            }
        }
        self.entries.insert(
            address.to_owned(),
            Entry {
                route,
                answered_at: now,
                generation: self.generation,
            },
        );
    }

    fn expire_all(&mut self) {
        self.generation = self.generation.wrapping_add(1);
    }
}

#[cfg(test)]
mod tests {
    use std::time::{Duration, Instant};

    use uuid::Uuid;

    use super::{Cache, FRESH_FOR, MAX_ENTRIES, Route, STALE_LIMIT};

    const ROUTE: Route = Route::Accepted(Uuid::from_u128(1));

    #[test]
    fn answers_are_fresh_for_a_short_time() {
        let now = Instant::now();
        let mut cache = Cache::default();
        cache.store("mail@example.test", ROUTE, now);
        assert_eq!(cache.fresh("mail@example.test", now), Some(ROUTE));
        assert_eq!(cache.fresh("other@example.test", now), None);
        assert_eq!(cache.fresh("mail@example.test", now + FRESH_FOR), None);
    }

    #[test]
    fn expired_answers_cover_an_outage_for_up_to_an_hour() {
        let now = Instant::now();
        let mut cache = Cache::default();
        cache.store("mail@example.test", ROUTE, now);
        let later = now + STALE_LIMIT.saturating_sub(Duration::from_secs(1));
        assert_eq!(cache.stale("mail@example.test", later), Some(ROUTE));
        assert_eq!(cache.stale("mail@example.test", now + STALE_LIMIT), None);
    }

    #[test]
    fn refresh_expires_answers_but_keeps_them_for_an_outage() {
        let now = Instant::now();
        let mut cache = Cache::default();
        cache.store("mail@example.test", ROUTE, now);
        cache.expire_all();
        assert_eq!(cache.fresh("mail@example.test", now), None);
        assert_eq!(cache.stale("mail@example.test", now), Some(ROUTE));
        cache.store("mail@example.test", Route::NotRouted, now);
        assert_eq!(
            cache.fresh("mail@example.test", now),
            Some(Route::NotRouted)
        );
    }

    #[test]
    fn a_full_cache_drops_answers_too_old_to_use() {
        let now = Instant::now();
        let mut cache = Cache::default();
        for index in 0..MAX_ENTRIES {
            cache.store(&format!("{index}@example.test"), ROUTE, now);
        }
        cache.store("late@example.test", ROUTE, now);
        assert_eq!(cache.fresh("late@example.test", now), None);
        let later = now + STALE_LIMIT;
        cache.store("late@example.test", ROUTE, later);
        assert_eq!(cache.fresh("late@example.test", later), Some(ROUTE));
        assert_eq!(cache.entries.len(), 1);
    }
}
