//! The randomness the policy uses to order MX hosts that share a preference.

/// A source of random indexes.
pub trait Source: Send + Sync {
    /// Returns an index in `0..bound`. `bound` is at least 1.
    fn below(&self, bound: usize) -> usize;
}

/// The operating system's random number generator.
#[derive(Clone, Copy, Debug, Default)]
pub struct System;

impl Source for System {
    fn below(&self, bound: usize) -> usize {
        let mut bytes = [0; 8];
        if let Err(error) = getrandom::fill(&mut bytes) {
            // Keeping the MX order is harmless: the policy only shuffles equal preferences
            // to spread load, and the order it falls back to is still a valid one.
            tracing::warn!(%error, "random source unavailable, keeping MX order");
            return 0;
        }
        let bound = u64::try_from(bound).unwrap_or(u64::MAX);
        usize::try_from(u64::from_le_bytes(bytes) % bound).unwrap_or(0)
    }
}
