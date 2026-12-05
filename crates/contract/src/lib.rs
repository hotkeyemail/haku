//! Internal Compute API contract.

use haku_core::email_address::EmailAddress;
use secrecy::SecretString;
use serde::{Deserialize, Serialize};

/// The control-plane operation for creating a mail account.
pub const CREATE_MAIL_ACCOUNT_PATH: &str = "/internal/mail-accounts";

/// Creates a mail account using the platform registry's route for its address.
#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct CreateMailAccountRequest {
    /// The address under a registered, routed domain.
    pub address: EmailAddress,
    /// The initial mail credential.
    pub password: SecretString,
}

/// The outcome of an idempotent mail account creation.
#[derive(Debug, Deserialize, Serialize)]
pub struct CreateMailAccountResponse {
    /// Whether this call inserted the mail account.
    pub created: bool,
}

/// The Edge operation that checks whether Edge may accept mail for an address.
pub const CHECK_RECIPIENT_PATH: &str = "/internal/recipients/check";

/// The Edge operation that stores a received message, sent as the raw request body.
pub const DELIVER_MESSAGE_PATH: &str = "/internal/messages";

/// The header naming a delivery's recipients, separated by commas.
///
/// Dot-atom addresses, the only form Compute accepts, cannot contain a comma.
pub const RECIPIENTS_HEADER: &str = "haku-recipients";

/// Largest message accepted by default, overridden by `HAKU_MAX_MESSAGE_SIZE`.
pub const DEFAULT_MAX_MESSAGE_SIZE: u64 = 25 * 1024 * 1024;

/// Asks whether an address belongs to a mail account in a routed domain.
#[derive(Debug, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub struct CheckRecipientRequest {
    /// The address from `RCPT TO`.
    pub address: EmailAddress,
}

/// Whether Edge may accept mail for the address.
#[derive(Clone, Copy, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum RecipientCheck {
    /// A mail account of a routed domain.
    Accepted,
    /// The domain is routed but has no such mail account.
    UnknownMailAccount,
    /// The domain is not routed, so accepting the mail would relay it.
    NotRouted,
}

/// The answer to a [`CheckRecipientRequest`].
#[derive(Debug, Deserialize, Serialize)]
pub struct CheckRecipientResponse {
    /// The outcome for the address.
    pub recipient: RecipientCheck,
}

/// The Edge operation that returns the JMAP session resource of the signed-in mail account.
pub const JMAP_SESSION_PATH: &str = "/internal/jmap/session";

/// The Edge operation that executes a JMAP API request, sent as the raw request body.
pub const JMAP_API_PATH: &str = "/internal/jmap/api";

/// The Edge operation that downloads a blob, followed by `/{accountId}/{blobId}/{name}`.
pub const JMAP_DOWNLOAD_PATH: &str = "/internal/jmap/download";

/// The header carrying the client's own `Authorization` value, since Edge's
/// secret occupies `Authorization` on calls to Compute.
pub const MAIL_AUTHORIZATION_HEADER: &str = "haku-mail-authorization";

/// The header naming the public origin clients reach Edge at, for the URLs in the session.
pub const JMAP_ORIGIN_HEADER: &str = "haku-jmap-origin";
