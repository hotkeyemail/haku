//! Non-queueing admission for active delivery attempts.

use std::{
    collections::HashMap,
    sync::{Mutex, MutexGuard},
};

use super::Concurrency;
use crate::destination::DnsName;

pub(super) struct Limiter {
    limits: Concurrency,
    counts: Mutex<Counts>,
}

#[derive(Default)]
struct Counts {
    total: usize,
    domains: HashMap<DnsName, usize>,
}

pub(super) struct Permit<'a> {
    limiter: &'a Limiter,
    domain: &'a DnsName,
}

impl Limiter {
    pub(super) fn new(limits: Concurrency) -> Self {
        Self {
            limits,
            counts: Mutex::default(),
        }
    }

    pub(super) fn acquire<'a>(&'a self, domain: &'a DnsName) -> Option<Permit<'a>> {
        let mut counts = self.counts();
        if counts.total == self.limits.global.get() {
            return None;
        }
        let count = counts.domains.entry(domain.clone()).or_default();
        if *count == self.limits.per_domain.get() {
            return None;
        }
        *count += 1;
        counts.total += 1;
        Some(Permit {
            limiter: self,
            domain,
        })
    }

    fn counts(&self) -> MutexGuard<'_, Counts> {
        self.counts
            .lock()
            .expect("admission bookkeeping must not panic")
    }
}

impl Drop for Permit<'_> {
    fn drop(&mut self) {
        let mut counts = self.limiter.counts();
        let count = counts
            .domains
            .get_mut(self.domain)
            .expect("a permit counts towards its domain");
        *count -= 1;
        if *count == 0 {
            counts.domains.remove(self.domain);
        }
        counts.total -= 1;
    }
}
