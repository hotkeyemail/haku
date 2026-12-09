//! Logging setup and redacting wrapper types shared by Haku's services.
//!
//! Services log through `tracing`. [`logging`] chooses the output format and filter, and
//! [`redact`] holds the types that keep mail content and secrets out of log lines.

pub mod logging;
pub mod redact;
