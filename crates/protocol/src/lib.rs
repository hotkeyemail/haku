//! Portable email protocol implementations.

#![deny(clippy::disallowed_methods, clippy::disallowed_types)]

pub mod imap;
pub mod jmap;
pub mod smtp;

/// Shared validation and preparation for outbound Messages.
pub mod submission;
