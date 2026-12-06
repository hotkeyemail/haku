//! Bounded cache of successful password checks.

use std::{
    collections::VecDeque,
    sync::{Mutex, PoisonError},
};

use hmac::{KeyInit, Mac, SimpleHmac};
use sha2::Sha256;
use subtle::ConstantTimeEq;

/// Maximum retained credential checks, an internal tuning bound for each Compute process.
const CAPACITY: usize = 1024;

/// Size of the process-local HMAC key generated during startup.
pub(crate) const KEY_LENGTH: usize = 64;

/// Remembers successful checks without retaining passwords or stored hashes.
pub(crate) struct CredentialCache {
    key: SimpleHmac<Sha256>,
    entries: Mutex<VecDeque<[u8; 32]>>,
}

impl CredentialCache {
    pub(crate) fn new(key: &[u8; KEY_LENGTH]) -> Self {
        Self {
            key: SimpleHmac::new(key.into()),
            entries: Mutex::default(),
        }
    }

    pub(super) fn fingerprint(
        &self,
        mail_account_key: &str,
        hash: &str,
        password: &str,
    ) -> [u8; 32] {
        let mut mac = self.key.clone();
        for part in [mail_account_key, hash, password] {
            mac.update(&part.len().to_be_bytes());
            mac.update(part.as_bytes());
        }
        mac.finalize().into_bytes().into()
    }

    pub(super) fn contains(&self, fingerprint: &[u8; 32]) -> bool {
        self.entries
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .iter()
            .any(|entry| bool::from(entry.ct_eq(fingerprint)))
    }

    pub(super) fn insert(&self, fingerprint: [u8; 32]) {
        let mut entries = self.entries.lock().unwrap_or_else(PoisonError::into_inner);
        // Concurrent verifications of the same password need only one entry.
        if entries.contains(&fingerprint) {
            return;
        }
        if entries.len() == CAPACITY {
            let _evicted = entries.pop_front();
        }
        entries.push_back(fingerprint);
    }
}

#[cfg(test)]
mod tests {
    use super::{CAPACITY, CredentialCache, KEY_LENGTH};

    #[test]
    fn only_the_same_account_hash_and_password_hit() {
        let cache = CredentialCache::new(&[1; KEY_LENGTH]);
        let valid = cache.fingerprint("mail-account", "hash", "password");
        assert!(!cache.contains(&valid));
        cache.insert(valid);
        assert!(cache.contains(&valid));
        assert!(!cache.contains(&cache.fingerprint("other", "hash", "password")));
        assert!(!cache.contains(&cache.fingerprint("mail-account", "new hash", "password")));
        assert!(!cache.contains(&cache.fingerprint("mail-account", "hash", "wrong")));
    }

    #[test]
    fn a_full_cache_evicts_the_oldest_entry() {
        let cache = CredentialCache::new(&[1; KEY_LENGTH]);
        let first = cache.fingerprint("first", "hash", "password");
        cache.insert(first);
        for index in 0..CAPACITY {
            cache.insert(cache.fingerprint(&index.to_string(), "hash", "password"));
        }
        assert!(!cache.contains(&first));
    }
}
