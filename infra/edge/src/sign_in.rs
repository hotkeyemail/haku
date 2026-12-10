//! Shared limits for SMTP Submission, IMAP and JMAP mail account sign-ins.

use std::{
    collections::HashMap,
    hash::{BuildHasher as _, RandomState},
    net::IpAddr,
    sync::{Arc, Mutex},
    time::{Duration, Instant},
};

use haku_core::email_address::EmailAddress;

/// Sliding window length for failed SMTP Submission, IMAP and JMAP sign-in limits (`docs/architecture.md#imap-access`).
const WINDOW: Duration = Duration::from_secs(60);

/// Maximum failed sign-in attempts allowed per client IP address inside [`WINDOW`].
const CLIENT_ATTEMPTS: u8 = 20;

/// Maximum failed sign-in attempts allowed per canonical mail account address inside [`WINDOW`].
const MAIL_ACCOUNT_ATTEMPTS: u8 = 5;

/// Cap on tracked rate-limit buckets so a flood of distinct peers or addresses cannot exhaust Edge memory.
const MAX_BUCKETS: usize = 16_384;

#[derive(Clone, Debug, Default)]
pub(crate) struct SignInLimits {
    buckets: Arc<Mutex<HashMap<Key, Bucket>>>,
    invalid_username_hasher: RandomState,
}

#[derive(Clone, Debug, Eq, Hash, PartialEq)]
enum Key {
    Client(IpAddr),
    MailAccount(String),
    InvalidUsername(u64),
}

#[derive(Debug)]
struct Bucket {
    expires: Instant,
    attempts: u8,
}

/// Holds capacity while Compute checks a credential, including concurrent checks.
pub(crate) struct Attempt {
    limits: SignInLimits,
    reservations: Vec<(Key, Instant)>,
}

impl SignInLimits {
    pub(crate) fn begin(&self, client: IpAddr, username: Option<&str>) -> Option<Attempt> {
        self.begin_at(client, username, Instant::now())
    }

    fn begin_at(&self, client: IpAddr, username: Option<&str>, now: Instant) -> Option<Attempt> {
        let mut keys = vec![(Key::Client(client.to_canonical()), CLIENT_ATTEMPTS)];
        if let Some(username) = username {
            let key = match username.parse::<EmailAddress>() {
                Ok(address) => Key::MailAccount(address.into()),
                // Malformed names can be much larger than an address, especially in HTTP Basic.
                Err(_) => Key::InvalidUsername(self.invalid_username_hasher.hash_one(username)),
            };
            keys.push((key, MAIL_ACCOUNT_ATTEMPTS));
        }
        let mut buckets = self.buckets.lock().expect("sign-in limits lock poisoned");
        if buckets.len() + keys.len() > MAX_BUCKETS {
            buckets.retain(|_, bucket| bucket.expires > now);
        }
        let new_buckets = keys
            .iter()
            .filter(|(key, _)| !buckets.contains_key(key))
            .count();
        if buckets.len() + new_buckets > MAX_BUCKETS
            || keys.iter().any(|(key, limit)| {
                buckets
                    .get(key)
                    .is_some_and(|bucket| bucket.expires > now && bucket.attempts >= *limit)
            })
        {
            return None;
        }
        let mut reservations = Vec::with_capacity(keys.len());
        for (key, _) in keys {
            let bucket = buckets.entry(key.clone()).or_insert(Bucket {
                expires: now + WINDOW,
                attempts: 0,
            });
            if bucket.expires <= now {
                bucket.expires = now + WINDOW;
                bucket.attempts = 0;
            }
            bucket.attempts += 1;
            reservations.push((key, bucket.expires));
        }
        Some(Attempt {
            limits: self.clone(),
            reservations,
        })
    }
}

impl Attempt {
    /// Keeps the reservation as a failed sign-in until the window expires.
    pub(crate) fn rejected(mut self) {
        self.reservations.clear();
    }
}

impl Drop for Attempt {
    fn drop(&mut self) {
        if self.reservations.is_empty() {
            return;
        }
        let mut buckets = self
            .limits
            .buckets
            .lock()
            .expect("sign-in limits lock poisoned");
        for (key, expires) in &self.reservations {
            if let Some(bucket) = buckets.get_mut(key)
                && bucket.expires == *expires
            {
                bucket.attempts -= 1;
                if bucket.attempts == 0 {
                    buckets.remove(key);
                }
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use std::{net::Ipv4Addr, time::Instant};

    use super::{MAIL_ACCOUNT_ATTEMPTS, SignInLimits, WINDOW};

    #[test]
    fn account_limit_spans_addresses_and_expires() {
        let limits = SignInLimits::default();
        let now = Instant::now();
        for host in 1..=MAIL_ACCOUNT_ATTEMPTS {
            limits
                .begin_at(
                    Ipv4Addr::new(192, 0, 2, host).into(),
                    Some("mail@EXAMPLE.test"),
                    now,
                )
                .expect("attempt")
                .rejected();
        }
        let other_client = Ipv4Addr::new(192, 0, 2, 100).into();
        assert!(
            limits
                .begin_at(other_client, Some("mail@example.test"), now)
                .is_none()
        );
        assert!(
            limits
                .begin_at(other_client, Some("mail@example.test"), now + WINDOW)
                .is_some()
        );
    }

    #[test]
    fn success_and_unavailable_checks_release_capacity() {
        let limits = SignInLimits::default();
        for _ in 0..100 {
            assert!(
                limits
                    .begin(Ipv4Addr::LOCALHOST.into(), Some("mail@example.test"))
                    .is_some()
            );
        }
    }
}
