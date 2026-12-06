//! Per-mail-account JMAP concurrency limits using RAII semaphore permits.

use std::{
    collections::HashMap,
    sync::{Arc, Mutex, Weak},
};

use haku_protocol::jmap::Limits;
use haku_storage::{InstanceId, MailAccountId};
use tokio::sync::{OwnedSemaphorePermit, Semaphore};

/// Number of keys a pool holds before an insert drops entries no permit still references.
///
/// `1024` is an internal tuning choice, not a protocol or provider limit, and no
/// configuration setting overrides it. It bounds the map's size without rescanning it on
/// every insert.
const PRUNE_THRESHOLD: usize = 1024;

type MailAccountKey = (InstanceId, MailAccountId);

/// Tracks in-flight JMAP API requests and uploads per mail account.
#[derive(Debug)]
pub(crate) struct ConcurrencyLimits {
    requests: LimitPool,
    uploads: LimitPool,
}

#[derive(Debug)]
struct LimitPool {
    limit: usize,
    entries: Mutex<HashMap<MailAccountKey, Weak<Semaphore>>>,
}

impl ConcurrencyLimits {
    /// Creates concurrency pools matching the advertised session limits.
    pub(crate) fn new(limits: &Limits) -> Self {
        Self {
            requests: LimitPool::new(limits.max_concurrent_requests),
            uploads: LimitPool::new(limits.max_concurrent_upload),
        }
    }

    /// Acquires an API request permit for `mail_account_id` in `instance_id`, if capacity remains.
    pub(crate) fn acquire_request(
        &self,
        instance_id: InstanceId,
        mail_account_id: &MailAccountId,
    ) -> Option<OwnedSemaphorePermit> {
        self.requests.try_acquire(instance_id, mail_account_id)
    }

    /// Acquires an upload permit for `mail_account_id` in `instance_id`, if capacity remains.
    pub(crate) fn acquire_upload(
        &self,
        instance_id: InstanceId,
        mail_account_id: &MailAccountId,
    ) -> Option<OwnedSemaphorePermit> {
        self.uploads.try_acquire(instance_id, mail_account_id)
    }
}

impl LimitPool {
    fn new(limit: u32) -> Self {
        let limit = usize::try_from(limit)
            .unwrap_or(Semaphore::MAX_PERMITS)
            .min(Semaphore::MAX_PERMITS);
        Self {
            limit,
            entries: Mutex::new(HashMap::new()),
        }
    }

    fn try_acquire(
        &self,
        instance_id: InstanceId,
        mail_account_id: &MailAccountId,
    ) -> Option<OwnedSemaphorePermit> {
        if self.limit == 0 {
            return None;
        }
        let key = (instance_id, mail_account_id.clone());
        let mut entries = self
            .entries
            .lock()
            .expect("JMAP concurrency limit lock is not poisoned");
        let semaphore = if let Some(semaphore) = entries.get(&key).and_then(Weak::upgrade) {
            semaphore
        } else {
            if entries.len() >= PRUNE_THRESHOLD {
                entries.retain(|_, entry| entry.strong_count() > 0);
            }
            let semaphore = Arc::new(Semaphore::new(self.limit));
            entries.insert(key, Arc::downgrade(&semaphore));
            semaphore
        };
        semaphore.try_acquire_owned().ok()
    }
}

#[cfg(test)]
mod tests {
    use haku_protocol::jmap::Limits;
    use haku_storage::{InstanceId, MailAccountId};

    use super::{ConcurrencyLimits, PRUNE_THRESHOLD};

    fn instance(id: u128) -> InstanceId {
        InstanceId::from(uuid::Uuid::from_u128(id))
    }

    fn mail_account(hex_byte: &str) -> MailAccountId {
        hex_byte
            .repeat(16)
            .parse()
            .expect("32 lowercase hex digits form a valid MailAccountId")
    }

    #[test]
    fn enforces_independent_request_and_upload_limits_per_mail_account() {
        let limits = Limits {
            max_concurrent_requests: 2,
            max_concurrent_upload: 1,
            ..Limits::DEFAULT
        };
        let concurrency = ConcurrencyLimits::new(&limits);
        let inst = instance(1);
        let mail_account_1 = mail_account("aa");
        let mail_account_2 = mail_account("bb");

        let req1 = concurrency.acquire_request(inst, &mail_account_1);
        let req2 = concurrency.acquire_request(inst, &mail_account_1);
        assert!(req1.is_some());
        assert!(req2.is_some());
        assert!(concurrency.acquire_request(inst, &mail_account_1).is_none());

        // Uploads have independent capacity on the same account.
        let up1 = concurrency.acquire_upload(inst, &mail_account_1);
        assert!(up1.is_some());
        assert!(concurrency.acquire_upload(inst, &mail_account_1).is_none());

        // Another account and another instance are isolated.
        assert!(concurrency.acquire_request(inst, &mail_account_2).is_some());
        assert!(concurrency.acquire_upload(inst, &mail_account_2).is_some());
        assert!(
            concurrency
                .acquire_request(instance(2), &mail_account_1)
                .is_some()
        );

        // Dropping permits restores capacity.
        drop(req1);
        assert!(concurrency.acquire_request(inst, &mail_account_1).is_some());
        drop(up1);
        assert!(concurrency.acquire_upload(inst, &mail_account_1).is_some());
        drop(req2);
    }

    #[test]
    fn zero_limit_rejects_all_requests() {
        let limits = Limits {
            max_concurrent_requests: 0,
            max_concurrent_upload: 0,
            ..Limits::DEFAULT
        };
        let concurrency = ConcurrencyLimits::new(&limits);
        let inst = instance(1);
        let mail_account = mail_account("cc");
        assert!(concurrency.acquire_request(inst, &mail_account).is_none());
        assert!(concurrency.acquire_upload(inst, &mail_account).is_none());
    }

    #[test]
    fn keeps_limiting_a_busy_mail_account_after_pruning() {
        let limits = Limits {
            max_concurrent_requests: 1,
            ..Limits::DEFAULT
        };
        let concurrency = ConcurrencyLimits::new(&limits);
        let inst = instance(1);
        let busy = mail_account("dd");
        let held = concurrency.acquire_request(inst, &busy);
        assert!(held.is_some());

        for index in 0..=PRUNE_THRESHOLD {
            let idle: MailAccountId = format!("{index:032x}")
                .parse()
                .expect("32 hex digits form a valid MailAccountId");
            assert!(concurrency.acquire_request(inst, &idle).is_some());
        }

        assert!(concurrency.acquire_request(inst, &busy).is_none());
        drop(held);
        assert!(concurrency.acquire_request(inst, &busy).is_some());
    }
}
