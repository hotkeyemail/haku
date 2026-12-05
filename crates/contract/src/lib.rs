//! Internal Compute API contract.

use haku_core::email_address::EmailAddress;
use secrecy::SecretString;
use serde::{Deserialize, Serialize};
use uuid::Uuid;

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
/// Each recipient is written `<instance id>:<address>`, so Compute stores the message without
/// reading the platform registry. Dot-atom addresses, the only form Compute accepts, contain
/// neither a comma nor a colon.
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
/// Most recipients one delivery may name, as in the SMTP session.
pub const MAX_DELIVERY_RECIPIENTS: usize = 100;

/// A delivery recipient and the instance Edge routed it to.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct DeliveryRecipient {
    /// The instance whose mail account receives the message.
    pub instance_id: Uuid,
    /// The mail account address.
    pub address: EmailAddress,
}

/// Writes recipients as the value of [`RECIPIENTS_HEADER`].
#[must_use]
pub fn format_recipients(recipients: &[DeliveryRecipient]) -> String {
    recipients
        .iter()
        .map(|recipient| format!("{}:{}", recipient.instance_id, recipient.address.as_str()))
        .collect::<Vec<_>>()
        .join(",")
}

/// Reads a [`RECIPIENTS_HEADER`] value: 1 to [`MAX_DELIVERY_RECIPIENTS`] valid recipients.
#[must_use]
pub fn parse_recipients(value: &str) -> Option<Vec<DeliveryRecipient>> {
    let recipients = value
        .split(',')
        .map(|item| {
            let (instance_id, address) = item.split_once(':')?;
            Some(DeliveryRecipient {
                instance_id: instance_id.parse().ok()?,
                address: address.parse().ok()?,
            })
        })
        .collect::<Option<Vec<_>>>()?;
    (1..=MAX_DELIVERY_RECIPIENTS)
        .contains(&recipients.len())
        .then_some(recipients)
}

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
    /// The instance the address's domain is routed to, unless the domain is not routed.
    pub instance_id: Option<Uuid>,
}

#[cfg(test)]
mod tests {
    use uuid::Uuid;

    use super::{DeliveryRecipient, MAX_DELIVERY_RECIPIENTS, format_recipients, parse_recipients};

    fn recipient(address: &str) -> DeliveryRecipient {
        DeliveryRecipient {
            instance_id: Uuid::from_u128(7),
            address: address.parse().expect("test address is valid"),
        }
    }

    #[test]
    fn recipients_round_trip_through_the_header() {
        let recipients = [recipient("a@example.test"), recipient("b@example.test")];
        let value = format_recipients(&recipients);
        assert_eq!(
            value,
            "00000000-0000-0000-0000-000000000007:a@example.test,\
             00000000-0000-0000-0000-000000000007:b@example.test"
        );
        assert_eq!(parse_recipients(&value).as_deref(), Some(&recipients[..]));
    }

    #[test]
    fn recipients_header_needs_instances_and_valid_addresses() {
        assert!(parse_recipients("").is_none());
        assert!(parse_recipients("a@example.test").is_none());
        assert!(parse_recipients("not-a-uuid:a@example.test").is_none());
        assert!(parse_recipients("00000000-0000-0000-0000-000000000007:not an address").is_none());
        let too_many = vec![recipient("a@example.test"); MAX_DELIVERY_RECIPIENTS + 1];
        assert!(parse_recipients(&format_recipients(&too_many)).is_none());
    }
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
    /// Wait for a change after this counter before returning a snapshot, when set.
    pub after_change: Option<u64>,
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
    /// The persisted change counter of the mail account at this snapshot.
    pub change_counter: u64,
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

/// The Edge operation that uploads a blob, followed by `/{accountId}/`, sent as the raw body.
pub const JMAP_UPLOAD_PATH: &str = "/internal/jmap/upload";

/// The header carrying the client's own `Authorization` value, since Edge's
/// secret occupies `Authorization` on calls to Compute.
pub const MAIL_AUTHORIZATION_HEADER: &str = "haku-mail-authorization";

/// The header naming the public origin clients reach Edge at, for the URLs in the session.
pub const JMAP_ORIGIN_HEADER: &str = "haku-jmap-origin";

/// The challenge sent with HTTP 401 for a JMAP sign-in.
pub const JMAP_BASIC_CHALLENGE: &str = r#"Basic realm="Haku", charset="UTF-8""#;

/// The Edge operation that streams JMAP state changes.
pub const JMAP_EVENT_SOURCE_PATH: &str = "/internal/jmap/eventsource";
