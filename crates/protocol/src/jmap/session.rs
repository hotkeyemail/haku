//! The session resource a client fetches to discover the server (RFC 8620 section 2).

use serde_json::{Map, Value, json};

use super::{CORE_CAPABILITY, Limits, MAIL_CAPABILITY, SUBMISSION_CAPABILITY};

/// Where clients fetch the session (RFC 8620 section 2.2).
pub const WELL_KNOWN_PATH: &str = "/.well-known/jmap";

/// Where clients send API requests.
pub const API_PATH: &str = "/jmap/api";

/// The prefix of download URLs, followed by account ID, blob ID and file name.
pub const DOWNLOAD_PATH: &str = "/jmap/download";

/// Where clients upload files, followed by the account ID.
pub const UPLOAD_PATH: &str = "/jmap/upload";

/// Where clients open an `EventSource` for push.
pub const EVENT_SOURCE_PATH: &str = "/jmap/eventsource";

/// Changes whenever what the session advertises changes for every mail account.
///
/// A mail account's session also names its own ID, so the session state is
/// this version followed by that ID.
const SESSION_VERSION: u32 = 2;

/// The Email sorts `Email/query` supports, advertised in the mail capability.
pub const EMAIL_SORT_PROPERTIES: [&str; 3] = ["receivedAt", "size", "subject"];

/// The collation used to compare strings (RFC 4790), the only one supported.
pub const COLLATION: &str = "i;ascii-casemap";

/// Longest Mailbox name in octets, advertised in the mail capability.
pub const MAX_SIZE_MAILBOX_NAME: u32 = 255;

/// The session of one mail account.
#[derive(Clone, Debug)]
pub struct Session<'a> {
    /// The public origin clients reach Edge at, such as `https://mail.example.com`.
    pub origin: &'a str,
    /// The address the client signed in with.
    pub username: &'a str,
    /// The JMAP account ID of the mail account.
    pub account_id: &'a str,
    /// The limits the server enforces.
    pub limits: &'a Limits,
}

impl Session<'_> {
    /// The session state, which every API response repeats.
    #[must_use]
    pub fn state(&self) -> String {
        format!("{SESSION_VERSION}-{}", self.account_id)
    }

    /// The session resource as JSON.
    #[must_use]
    pub fn to_json(&self) -> Value {
        let origin = self.origin.trim_end_matches('/');
        let limits = self.limits;
        let mut capabilities = Map::new();
        capabilities.insert(
            CORE_CAPABILITY.into(),
            json!({
                "maxSizeUpload": limits.max_size_upload,
                "maxConcurrentUpload": limits.max_concurrent_upload,
                "maxSizeRequest": limits.max_size_request,
                "maxConcurrentRequests": limits.max_concurrent_requests,
                "maxCallsInRequest": limits.max_calls_in_request,
                "maxObjectsInGet": limits.max_objects_in_get,
                "maxObjectsInSet": limits.max_objects_in_set,
                "collationAlgorithms": [COLLATION],
            }),
        );
        capabilities.insert(MAIL_CAPABILITY.into(), json!({}));
        capabilities.insert(SUBMISSION_CAPABILITY.into(), json!({}));
        let mut account_capabilities = Map::new();
        account_capabilities.insert(
            MAIL_CAPABILITY.into(),
            json!({
                "maxMailboxesPerEmail": null,
                "maxMailboxDepth": null,
                "maxSizeMailboxName": MAX_SIZE_MAILBOX_NAME,
                "maxSizeAttachmentsPerEmail": limits.max_size_upload,
                "emailQuerySortOptions": EMAIL_SORT_PROPERTIES,
                "mayCreateTopLevelMailbox": true,
            }),
        );
        account_capabilities.insert(
            SUBMISSION_CAPABILITY.into(),
            json!({"maxDelayedSend": 0, "submissionExtensions": {}}),
        );
        let mut accounts = Map::new();
        accounts.insert(
            self.account_id.into(),
            json!({
                "name": self.username,
                "isPersonal": true,
                "isReadOnly": false,
                "accountCapabilities": account_capabilities,
            }),
        );
        let mut primary_accounts = Map::new();
        primary_accounts.insert(MAIL_CAPABILITY.into(), self.account_id.into());
        primary_accounts.insert(SUBMISSION_CAPABILITY.into(), self.account_id.into());
        json!({
            "capabilities": capabilities,
            "accounts": accounts,
            "primaryAccounts": primary_accounts,
            "username": self.username,
            "apiUrl": format!("{origin}{API_PATH}"),
            "downloadUrl": format!("{origin}{DOWNLOAD_PATH}/{{accountId}}/{{blobId}}/{{name}}?type={{type}}"),
            "uploadUrl": format!("{origin}{UPLOAD_PATH}/{{accountId}}/"),
            "eventSourceUrl": format!("{origin}{EVENT_SOURCE_PATH}?types={{types}}&closeafter={{closeafter}}&ping={{ping}}"),
            "state": self.state(),
        })
    }
}

#[cfg(test)]
mod tests {
    use super::{Session, WELL_KNOWN_PATH};
    use crate::jmap::{Limits, SUPPORTED_CAPABILITIES};

    #[test]
    fn session_advertises_only_supported_capabilities_and_one_account() {
        let session = Session {
            origin: "https://mail.example.test/",
            username: "someone@example.test",
            account_id: "a1",
            limits: &Limits::DEFAULT,
        }
        .to_json();
        let capabilities: Vec<_> = session["capabilities"]
            .as_object()
            .map_or_else(Vec::new, |map| map.keys().map(String::as_str).collect());
        assert_eq!(capabilities, SUPPORTED_CAPABILITIES);
        assert_eq!(
            session["primaryAccounts"]["urn:ietf:params:jmap:mail"],
            "a1"
        );
        assert_eq!(
            session["accounts"].as_object().map(serde_json::Map::len),
            Some(1)
        );
        assert_eq!(session["apiUrl"], "https://mail.example.test/jmap/api");
        assert_eq!(
            session["downloadUrl"],
            "https://mail.example.test/jmap/download/{accountId}/{blobId}/{name}?type={type}"
        );
        assert!(WELL_KNOWN_PATH.starts_with("/.well-known/"));
    }
}
