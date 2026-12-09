//! The randomness the policy uses to order MX hosts that share a preference.

use std::num::NonZeroUsize;

/// A source of random indexes.
pub trait Source: Send + Sync {
    /// Returns an index in `0..bound`.
    fn below(&self, bound: NonZeroUsize) -> usize;
}

/// The operating system's random number generator.
#[derive(Clone, Copy, Debug, Default)]
pub struct System;

impl Source for System {
    fn below(&self, bound: NonZeroUsize) -> usize {
        let mut bytes = [0; 8];
        let drawn = getrandom::fill(&mut bytes).map(|()| u64::from_le_bytes(bytes));
        index_below(drawn, bound)
    }
}

/// Turns a draw into an index in `0..bound`.
///
/// Without a draw it returns the last index. In the policy's Fisher–Yates shuffle that swaps
/// each host with itself, so the MX order stays as the DNS server gave it.
fn index_below(drawn: Result<u64, getrandom::Error>, bound: NonZeroUsize) -> usize {
    let drawn = match drawn {
        Ok(drawn) => drawn,
        Err(error) => {
            // Keeping the order is harmless: the shuffle only spreads load.
            tracing::warn!(
                event = "destination.random_unavailable",
                %error,
                "random source unavailable, keeping MX order"
            );
            return bound.get() - 1;
        }
    };
    // The remainder favors low indexes by less than one part in 2^64 / bound, which is
    // nothing for the handful of hosts that share a preference.
    let wide = u64::try_from(bound.get()).unwrap_or(u64::MAX);
    usize::try_from(drawn % wide).unwrap_or_default()
}

#[cfg(test)]
mod tests {
    use std::num::NonZeroUsize;

    use super::{Source, index_below};

    /// The system source on a host whose random number generator fails.
    struct Broken;

    impl Source for Broken {
        fn below(&self, bound: NonZeroUsize) -> usize {
            index_below(Err(getrandom::Error::UNSUPPORTED), bound)
        }
    }

    #[test]
    fn without_randomness_the_shuffle_keeps_the_order() {
        // Catches: a fallback that reorders MX hosts the same way every time, putting all
        // the load on one of them.
        let mut hosts = ["a", "b", "c", "d"];

        crate::destination::shuffle(&mut hosts, &Broken);

        assert_eq!(hosts, ["a", "b", "c", "d"]);
    }
}
