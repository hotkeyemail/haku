//! Domain model and mail engine.

#![deny(clippy::disallowed_methods, clippy::disallowed_types)]

pub mod delivery;
pub mod email_address;
pub mod message;
pub mod thread;

/// Shared validation and outcomes for accepting outbound mail.
pub mod submission;
