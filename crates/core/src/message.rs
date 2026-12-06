//! Identifiers of stored messages and their place in threads and mailboxes.

use std::{fmt, num::NonZeroU32};

use uuid::Uuid;

/// The stable identity of a message in one mail account, kept across mailboxes.
#[derive(Clone, Copy, Debug, Eq, Hash, PartialEq)]
pub struct MessageId(Uuid);

/// The identity of a thread, which is the ID of the first message stored in it.
#[derive(Clone, Copy, Debug, Eq, Hash, PartialEq)]
pub struct ThreadId(Uuid);

/// Encoded envelope and MIME body structure for a stored message.
#[derive(Clone, Debug, Default, PartialEq, Eq, serde::Deserialize, serde::Serialize)]
pub struct ImapMetadata {
    /// The encoded IMAP ENVELOPE value.
    pub envelope: Vec<u8>,
    /// The encoded IMAP BODYSTRUCTURE value.
    pub body_structure: Vec<u8>,
}

/// An IMAP unique identifier of a message in one mailbox, never zero (RFC 3501 section 2.3.1.1).
#[derive(
    Clone, Copy, Debug, Eq, Hash, Ord, PartialEq, PartialOrd, serde::Deserialize, serde::Serialize,
)]
#[serde(transparent)]
pub struct Uid(NonZeroU32);

macro_rules! uuid_identifier {
    ($name:ident) => {
        impl From<Uuid> for $name {
            fn from(id: Uuid) -> Self {
                Self(id)
            }
        }

        impl From<$name> for Uuid {
            fn from(id: $name) -> Self {
                id.0
            }
        }

        impl fmt::Display for $name {
            fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
                self.0.fmt(formatter)
            }
        }
    };
}

uuid_identifier!(MessageId);
uuid_identifier!(ThreadId);

impl From<MessageId> for ThreadId {
    fn from(first_message: MessageId) -> Self {
        Self(first_message.0)
    }
}

impl Uid {
    /// Returns the UID, or `None` for zero.
    #[must_use]
    pub fn new(value: u32) -> Option<Self> {
        NonZeroU32::new(value).map(Self)
    }

    /// Returns the UID as a number.
    #[must_use]
    pub fn get(self) -> u32 {
        self.0.get()
    }
}

impl fmt::Display for Uid {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        self.0.fmt(formatter)
    }
}

#[cfg(test)]
mod tests {
    use super::Uid;

    #[test]
    fn uid_json_round_trip_rejects_zero() -> Result<(), serde_json::Error> {
        let uid = Uid::new(42).expect("42 is nonzero");
        assert_eq!(serde_json::to_string(&uid)?, "42");
        assert_eq!(serde_json::from_str::<Uid>("42")?, uid);
        assert!(serde_json::from_str::<Uid>("0").is_err());
        Ok(())
    }
}
