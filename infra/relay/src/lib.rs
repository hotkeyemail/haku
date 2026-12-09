//! The opt-in Haku relay, which makes direct-to-MX SMTP connections for Worker.
//!
//! The crate holds the [`destination`] policy so far: which socket addresses a destination
//! domain may be contacted at, and the outcome when none may be.

pub mod destination;
