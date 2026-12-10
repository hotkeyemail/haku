//! JMAP (RFC 8620 and RFC 8621) as values and pure functions that do no I/O.
//!
//! The host parses a request with [`request::parse_request`], resolves each
//! call's result references with [`request::resolve_references`], runs the
//! method against its storage, and collects the answers in a
//! [`request::Response`]. The modules below hold the parts of method
//! semantics that do not need storage: state strings, paging of changes and
//! query results, and the Email properties read from a message's bytes.

pub mod changes;
pub mod email;
pub mod query;
pub mod request;
pub mod session;
pub mod set;
pub mod state;
pub mod submission;

/// The capability of the Core protocol (RFC 8620 section 2).
pub const CORE_CAPABILITY: &str = "urn:ietf:params:jmap:core";

/// The capability of the Mail data types (RFC 8621 section 1.3.1).
pub const MAIL_CAPABILITY: &str = "urn:ietf:params:jmap:mail";

/// The capability for Identity and `EmailSubmission` (RFC 8621 section 1.3.2).
pub const SUBMISSION_CAPABILITY: &str = "urn:ietf:params:jmap:submission";

/// The capabilities Haku supports, in the order the session lists them.
pub const SUPPORTED_CAPABILITIES: [&str; 3] =
    [CORE_CAPABILITY, MAIL_CAPABILITY, SUBMISSION_CAPABILITY];

/// The limits the server enforces and advertises in the session (RFC 8620 section 2).
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct Limits {
    /// Largest file a client may upload, in octets.
    pub max_size_upload: u64,
    /// Concurrent uploads the server accepts from one client.
    pub max_concurrent_upload: u32,
    /// Largest request body, in octets.
    pub max_size_request: u64,
    /// Concurrent requests the server accepts from one client.
    pub max_concurrent_requests: u32,
    /// Method calls in one request.
    pub max_calls_in_request: usize,
    /// Objects one `/get` call may return.
    pub max_objects_in_get: usize,
    /// Objects one `/set` call may create, update or destroy.
    pub max_objects_in_set: usize,
}

impl Limits {
    /// The limits Haku uses until they become deployment settings.
    ///
    /// RFC 8620 section 2 suggests at least 50,000,000 octets for uploads,
    /// 10,000,000 for requests, 4 concurrent uploads and requests, 16 calls
    /// and 500 objects per `/get` and `/set`.
    pub const DEFAULT: Self = Self {
        max_size_upload: 50_000_000,
        max_concurrent_upload: 4,
        max_size_request: 10_000_000,
        max_concurrent_requests: 4,
        max_calls_in_request: 16,
        max_objects_in_get: 500,
        max_objects_in_set: 500,
    };
}
