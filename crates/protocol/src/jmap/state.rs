//! State strings derived from a mail account's change counter (RFC 8620 section 1.6.3).

use std::{fmt, str::FromStr};

/// A JMAP state: the mail account's change counter when the data was read.
///
/// Every data type shares the counter, so a type's state can move when only
/// another type changed; `/changes` then reports nothing for it, which RFC
/// 8620 section 5.2 allows. The string is the counter in decimal.
#[derive(Clone, Copy, Debug, Eq, Hash, Ord, PartialEq, PartialOrd)]
pub struct State(u64);

/// The text is not a state this server handed out.
#[derive(Debug, thiserror::Error)]
#[error("unknown state string")]
pub struct UnknownState;

impl State {
    /// The state at this change counter.
    #[must_use]
    pub fn new(change_counter: u64) -> Self {
        Self(change_counter)
    }

    /// The change counter the state stands for.
    #[must_use]
    pub fn change_counter(self) -> u64 {
        self.0
    }
}

impl FromStr for State {
    type Err = UnknownState;

    fn from_str(text: &str) -> Result<Self, Self::Err> {
        // Only the canonical form this server writes, so each state has one string.
        let canonical = text == "0" || (!text.is_empty() && !text.starts_with('0'));
        if !canonical || !text.bytes().all(|byte| byte.is_ascii_digit()) {
            return Err(UnknownState);
        }
        text.parse().map(Self).map_err(|_overflow| UnknownState)
    }
}

impl fmt::Display for State {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        self.0.fmt(formatter)
    }
}

#[cfg(test)]
mod tests {
    use super::State;

    #[test]
    fn state_round_trips_and_has_one_spelling() {
        assert_eq!(
            State::new(42).to_string().parse::<State>().ok(),
            Some(State::new(42))
        );
        assert_eq!("0".parse::<State>().ok(), Some(State::new(0)));
        for foreign in ["", "042", "+1", "-1", "1a", "18446744073709551616"] {
            assert!(
                foreign.parse::<State>().is_err(),
                "{foreign} is not a state"
            );
        }
    }
}
