//! Portable email protocol implementations.

#![deny(clippy::disallowed_methods, clippy::disallowed_types)]

pub mod imap;
pub mod jmap;

/// The failure notice stored for a sender when delivery fails or ends unconfirmed.
pub mod notice;

pub mod smtp;

/// Shared validation and preparation for outbound Messages.
pub mod submission;
