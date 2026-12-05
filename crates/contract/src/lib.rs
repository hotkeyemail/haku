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

/// The header carrying the SMTP client's IP address.
pub const CLIENT_IP_HEADER: &str = "haku-client-ip";

/// The header carrying the domain the client gave in `EHLO` or `HELO`.
pub const HELO_HEADER: &str = "haku-helo";

/// The header carrying the `MAIL FROM` address, empty for the null reverse-path.
pub const MAIL_FROM_HEADER: &str = "haku-mail-from";

/// The header carrying the name of the Edge host that received the message.
///
/// Compute records it as the `authserv-id` of the `Authentication-Results` header (RFC 8601 section 2.5).
pub const RECEIVED_BY_HEADER: &str = "haku-received-by";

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

/// The Edge operation that checks a mail account's credentials.
pub const AUTHENTICATE_MAIL_ACCOUNT_PATH: &str = "/internal/mail-accounts/authenticate";

/// The Edge operation that lists a mail account's mailbox names.
pub const LIST_MAILBOXES_PATH: &str = "/internal/mailboxes/list";

/// The Edge operation that reads a mailbox and its messages.
pub const READ_MAILBOX_PATH: &str = "/internal/mailboxes/read";

/// The Edge operation that returns a message as stored, as the raw response body.
pub const READ_MESSAGE_PATH: &str = "/internal/messages/read";

/// Checks the credentials a mail client presented.
#[derive(Debug, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub struct AuthenticateMailAccountRequest {
    /// The user name as the client sent it; Compute parses it as an address.
    pub username: String,
    /// The password as the client sent it.
    #[serde(serialize_with = "expose")]
    pub password: SecretString,
}

/// The answer to an [`AuthenticateMailAccountRequest`].
#[derive(Debug, Deserialize, Serialize)]
pub struct AuthenticateMailAccountResponse {
    /// The signed-in mail account, or `None` when the credentials are wrong.
    pub mail_account: Option<MailAccountAccess>,
}

/// A mail account Edge has authenticated, named in every later request of the connection.
///
/// Only Compute issues it, so the instance comes from Compute's routing,
/// never from a value the client sent.
#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(deny_unknown_fields)]
pub struct MailAccountAccess {
    /// The instance the mail account belongs to.
    pub instance_id: String,
    /// The mail account's ID in its instance.
    pub mail_account_id: String,
}

/// Lists the mailboxes of a mail account.
#[derive(Debug, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub struct ListMailboxesRequest {
    /// The authenticated mail account.
    pub mail_account: MailAccountAccess,
}

/// The answer to a [`ListMailboxesRequest`].
#[derive(Debug, Deserialize, Serialize)]
pub struct ListMailboxesResponse {
    /// Every mailbox name, INBOX first.
    pub names: Vec<String>,
}

/// Reads one mailbox of a mail account by name.
#[derive(Debug, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub struct ReadMailboxRequest {
    /// The authenticated mail account.
    pub mail_account: MailAccountAccess,
    /// The mailbox name, with INBOX in capitals.
    pub name: String,
}

/// The answer to a [`ReadMailboxRequest`].
#[derive(Debug, Deserialize, Serialize)]
pub struct ReadMailboxResponse {
    /// The mailbox, or `None` when the mail account has no such mailbox.
    pub mailbox: Option<MailboxContents>,
}

/// A mailbox and its messages at one moment.
#[derive(Debug, Deserialize, Serialize)]
pub struct MailboxContents {
    /// The mailbox ID to name in a [`ReadMessageRequest`].
    pub id: String,
    /// The IMAP UIDVALIDITY.
    pub uid_validity: u32,
    /// The UID the next message will get.
    pub uid_next: u32,
    /// The messages in ascending UID order.
    pub messages: Vec<MailboxMessage>,
}

/// One message of a mailbox.
#[derive(Clone, Copy, Debug, Deserialize, Serialize)]
pub struct MailboxMessage {
    /// The message's UID in the mailbox.
    pub uid: u32,
    /// Size of the stored message in octets.
    pub size: u64,
    /// When the message was received, in seconds since the Unix epoch.
    pub received_at: i64,
}

/// Reads a stored message by its UID in a mailbox.
#[derive(Debug, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub struct ReadMessageRequest {
    /// The authenticated mail account.
    pub mail_account: MailAccountAccess,
    /// The mailbox ID from [`MailboxContents::id`].
    pub mailbox_id: String,
    /// The message's UID in the mailbox.
    pub uid: u32,
}

/// Serializes a secret only where a request must carry it to Compute.
fn expose<S: serde::Serializer>(secret: &SecretString, serializer: S) -> Result<S::Ok, S::Error> {
    serializer.serialize_str(secrecy::ExposeSecret::expose_secret(secret))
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
