//! Internal Compute API contract.

use haku_core::email_address::EmailAddress;
use haku_core::message::Uid;
use secrecy::SecretString;
use serde::{Deserialize, Serialize};
use uuid::Uuid;

/// Queues a Test Send using the control-plane credential.
pub const PREPARE_TEST_SEND_PATH: &str = "/internal/sending/test";

/// Releases the Message Object of a finished Test Send using Worker's credential.
pub const RELEASE_TEST_SEND_PATH: &str = "/internal/worker/sending/test/release";

/// Isolates ephemeral Test Send objects from ordinary Message Objects.
pub const TEST_SEND_DIRECTORY: &str = "test-sends";

/// Refuses a Test Send for a Domain with Haku-managed DKIM, which cannot be signed yet.
pub const HAKU_MANAGED_DKIM_UNSUPPORTED: &str = "haku_managed_dkim_unsupported";

/// The body of a [`PrepareTestSendRequest`] refused for a reason that its status does not name. A
/// request body that could not be read is answered without one.
#[derive(Debug, Deserialize, Serialize)]
pub struct TestSendErrorResponse {
    /// The stable reason, such as [`HAKU_MANAGED_DKIM_UNSUPPORTED`].
    pub error: String,
}

/// Validated input for a Test Send, including its client-generated correlation ID.
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub struct PrepareTestSendRequest {
    /// The ID printed by the Administrator's command.
    pub test_id: Uuid,
    /// The catalog lookup's observed owner. Compute resolves ownership again before queueing.
    pub expected_instance_id: Uuid,
    /// The canonical Domain to test.
    pub domain: String,
    /// The sending Mail Account's address.
    pub from: EmailAddress,
    /// The one explicit test recipient.
    pub to: EmailAddress,
    /// A named entry in Worker's catalog.
    pub connection: String,
}

impl std::fmt::Debug for PrepareTestSendRequest {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        formatter
            .debug_struct("PrepareTestSendRequest")
            .field("test_id", &self.test_id)
            .finish_non_exhaustive()
    }
}

/// Identifies a Test Send without granting access to its message contents.
#[derive(Debug, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub struct TestSendId {
    /// The Test Send ID.
    pub test_id: Uuid,
}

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

/// The control-plane operation for removing a mail account.
pub const REMOVE_MAIL_ACCOUNT_PATH: &str = "/internal/mail-accounts/remove";

/// Removes a mail account using the platform registry's route for its address.
#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct RemoveMailAccountRequest {
    /// The address under a registered, routed domain.
    pub address: EmailAddress,
}

/// The Edge operation that waits for committed routing changes.
pub const ROUTING_CHANGES_PATH: &str = "/internal/routing/changes";

/// Maximum time Compute waits before answering a routing subscription.
pub const ROUTING_CHANGE_WAIT: std::time::Duration = std::time::Duration::from_secs(15);

/// The latest routing revision known to Edge.
#[derive(Debug, Deserialize, Serialize)]
pub struct RoutingChangeQuery {
    /// Omit this on the initial request to obtain the current revision immediately.
    pub since: Option<Uuid>,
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

/// The header carrying the ID Edge gives each request to Compute, which Compute logs so one request
/// can be followed across both services. The value is a UUID.
pub const REQUEST_ID_HEADER: &str = "x-haku-request-id";

/// The header carrying the `MAIL FROM` address, empty for the null reverse-path.
pub const MAIL_FROM_HEADER: &str = "haku-mail-from";

/// The header carrying the name of the Edge host that received the message.
///
/// Compute records it in Edge's `Received` trace header (RFC 5321 section 4.4)
/// and as the `authserv-id` of the `Authentication-Results` header (RFC 8601 section 2.5).
pub const RECEIVED_BY_HEADER: &str = "haku-received-by";

/// The header carrying the SMTP transmission protocol (`SMTP`, `SMTPS`, `ESMTP`, or `ESMTPS`)
/// for Edge's `Received` trace header (RFC 5321 section 4.4 and RFC 3848).
pub const RECEIVED_WITH_HEADER: &str = "haku-received-with";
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

/// How many days a Message is retried by default, overridden by `HAKU_MAX_RETRY_WINDOW_DAYS`.
/// Every service that reads the setting shares this default, so their retry windows agree.
pub const DEFAULT_MAX_RETRY_WINDOW_DAYS: u32 = 5;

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

/// The control-plane operation for managing a domain's DKIM selectors and signing mode.
pub const DKIM_PATH: &str = "/internal/dkim";

/// A DKIM operation on one domain, named by its `action`.
///
/// Every action except `status` changes state. Each answers with the domain's [`DkimDomainResponse`]
/// after the change.
#[derive(Debug, Deserialize)]
#[serde(tag = "action", rename_all = "snake_case", deny_unknown_fields)]
pub enum DkimRequest {
    /// Reports the domain's selectors and key readiness, without changing anything.
    Status {
        /// The instance the Administrator names. The domain must be routed to it.
        instance_id: Uuid,
        /// The domain.
        domain: String,
    },
    /// Stages a pending selector, generating its name unless the Administrator supplies one.
    Stage {
        /// The instance the Administrator names.
        instance_id: Uuid,
        /// The domain.
        domain: String,
        /// The selector name the Administrator chose, if any.
        selector: Option<String>,
    },
    /// Activates a pending selector after a fresh DNS check of its record.
    Activate {
        /// The instance the Administrator names.
        instance_id: Uuid,
        /// The domain.
        domain: String,
        /// The pending selector to activate.
        selector: String,
    },
    /// Discards a pending selector, deleting its key and reserving its name.
    Discard {
        /// The instance the Administrator names.
        instance_id: Uuid,
        /// The domain.
        domain: String,
        /// The pending selector to discard.
        selector: String,
    },
    /// Revokes the active selector and deletes its key.
    Revoke {
        /// The instance the Administrator names.
        instance_id: Uuid,
        /// The domain.
        domain: String,
        /// The active selector to revoke.
        selector: String,
    },
    /// Marks a retiring or revoked selector removed, once its DNS record is gone unless forced.
    MarkRemoved {
        /// The instance the Administrator names.
        instance_id: Uuid,
        /// The domain.
        domain: String,
        /// The selector whose record was removed.
        selector: String,
        /// Whether to mark it removed while its record may still be published.
        #[serde(default)]
        force: bool,
    },
    /// Changes the domain's signing mode.
    SetMode {
        /// The instance the Administrator names.
        instance_id: Uuid,
        /// The domain.
        domain: String,
        /// The new mode.
        mode: DkimDomainMode,
    },
}

impl DkimRequest {
    /// The instance the Administrator named.
    #[must_use]
    pub fn instance_id(&self) -> Uuid {
        match self {
            Self::Status { instance_id, .. }
            | Self::Stage { instance_id, .. }
            | Self::Activate { instance_id, .. }
            | Self::Discard { instance_id, .. }
            | Self::Revoke { instance_id, .. }
            | Self::MarkRemoved { instance_id, .. }
            | Self::SetMode { instance_id, .. } => *instance_id,
        }
    }

    /// The domain the request operates on.
    #[must_use]
    pub fn domain(&self) -> &str {
        match self {
            Self::Status { domain, .. }
            | Self::Stage { domain, .. }
            | Self::Activate { domain, .. }
            | Self::Discard { domain, .. }
            | Self::Revoke { domain, .. }
            | Self::MarkRemoved { domain, .. }
            | Self::SetMode { domain, .. } => domain,
        }
    }
}

/// Whether a domain signs its mail with a Haku key.
#[derive(Clone, Copy, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum DkimDomainMode {
    /// The external provider signs; Haku holds no key for the domain.
    ProviderManaged,
    /// Compute signs with the domain's active selector.
    HakuManaged,
}

/// The lifecycle state of a selector.
#[derive(Clone, Copy, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum DkimSelectorState {
    /// Staged and published, not yet signing.
    Pending,
    /// Signing the domain's new Submissions.
    Active,
    /// Demoted, with its record kept published for the grace window.
    Retiring,
    /// Withdrawn, with its key deleted.
    Revoked,
    /// Its DNS record has been removed.
    Removed,
}

/// What an Administrator should do with a selector's DNS record.
#[derive(Clone, Copy, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum DkimDisposition {
    /// Keep the record published until the grace window ends.
    KeepPublished,
    /// The grace window has ended, so the record may be removed and then marked removed.
    SafeToRemove,
    /// Remove the record now.
    RemoveImmediately,
}

/// Whether Compute can use the key-encryption key for a domain's stored keys.
#[derive(Clone, Copy, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum KeyEncryptionKeyReadiness {
    /// Configured, and it sealed every stored key.
    Ready,
    /// Not configured on this Compute.
    Missing,
    /// Configured, but other keys were sealed with a different key.
    Mismatch,
}

/// One selector in a [`DkimDomainResponse`].
#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize)]
pub struct DkimSelectorResponse {
    /// The selector name.
    pub name: String,
    /// The lifecycle state.
    pub state: DkimSelectorState,
    /// The name of the key record, `<name>._domainkey.<domain>`.
    pub dns_name: String,
    /// The value to publish in the key record.
    pub txt_value: String,
    /// Whether Compute still holds this selector's private key.
    pub private_key_present: bool,
    /// What to do with the record, once the selector is retiring, revoked or removed.
    pub disposition: Option<DkimDisposition>,
    /// When the record may be removed, in Unix seconds, once the selector is retiring or revoked.
    pub remove_dns_after: Option<i64>,
}

/// A domain's DKIM state, returned by every [`DkimRequest`].
#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize)]
pub struct DkimDomainResponse {
    /// The domain.
    pub domain: String,
    /// The signing mode.
    pub mode: DkimDomainMode,
    /// Whether the key-encryption key is usable for the stored keys.
    pub key_encryption_key: KeyEncryptionKeyReadiness,
    /// Every selector of the domain, oldest first.
    pub selectors: Vec<DkimSelectorResponse>,
}

/// The body of a refused [`DkimRequest`]: a stable reason, never a key or a DNS answer.
#[derive(Debug, Deserialize, Serialize)]
pub struct DkimErrorResponse {
    /// The stable reason, such as `domain_not_owned` or `dns_record_present`.
    pub error: String,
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
#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize)]
pub struct MailboxMessage {
    /// The message's UID in the mailbox.
    pub uid: Uid,
    /// Size of the stored message in octets.
    pub size: u64,
    /// When the message was received, in seconds since the Unix epoch.
    pub received_at: i64,
    /// Whether `\Deleted` is set in this mailbox.
    pub deleted: bool,
    /// Persistent keywords on the message.
    pub keywords: Vec<String>,
    /// Encoded IMAP envelope, if available.
    pub envelope: Option<Vec<u8>>,
    /// Encoded IMAP body structure, if available.
    pub body_structure: Option<Vec<u8>>,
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
    pub uid: Uid,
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

/// The Edge operation that lists a mail account's subscribed mailbox names.
pub const LIST_SUBSCRIBED_MAILBOXES_PATH: &str = "/internal/mailboxes/subscribed";

/// The Edge operation that creates a mailbox.
pub const CREATE_MAILBOX_PATH: &str = "/internal/mailboxes/create";

/// The Edge operation that deletes a mailbox.
pub const DELETE_MAILBOX_PATH: &str = "/internal/mailboxes/delete";

/// The Edge operation that renames a mailbox.
pub const RENAME_MAILBOX_PATH: &str = "/internal/mailboxes/rename";

/// The Edge operation that subscribes or unsubscribes a mailbox.
pub const SUBSCRIBE_MAILBOX_PATH: &str = "/internal/mailboxes/subscribe";

/// The Edge operation that updates flags on messages in a mailbox.
pub const STORE_FLAGS_PATH: &str = "/internal/mailboxes/flags";

/// The Edge operation that copies messages to another mailbox.
pub const COPY_MESSAGES_PATH: &str = "/internal/mailboxes/copy";

/// The Edge operation that moves messages to another mailbox.
pub const MOVE_MESSAGES_PATH: &str = "/internal/mailboxes/move";

/// The Edge operation that expunges `\Deleted` messages from a mailbox.
pub const EXPUNGE_MAILBOX_PATH: &str = "/internal/mailboxes/expunge";

/// The Edge operation that appends a message to a mailbox, sent as the raw request body.
pub const APPEND_MESSAGE_PATH: &str = "/internal/mailboxes/append";

/// The header carrying base64-encoded JSON metadata for [`APPEND_MESSAGE_PATH`].
pub const APPEND_REQUEST_HEADER: &str = "haku-append-request";

/// The Edge operation that searches a mailbox with plain SQL.
pub const SEARCH_MAILBOX_PATH: &str = "/internal/mailboxes/search";

/// One entry in a mail account's IMAP subscription list.
#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize)]
pub struct SubscribedMailbox {
    /// The subscribed mailbox name.
    pub name: String,
    /// Whether an active mailbox with this name currently exists.
    pub selectable: bool,
}

/// The answer to a [`LIST_SUBSCRIBED_MAILBOXES_PATH`] request.
#[derive(Debug, Deserialize, Serialize)]
pub struct ListSubscribedMailboxesResponse {
    /// Every subscribed mailbox, INBOX first.
    pub mailboxes: Vec<SubscribedMailbox>,
}

/// Creates a mailbox for a mail account.
#[derive(Debug, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub struct CreateMailboxRequest {
    /// The authenticated mail account.
    pub mail_account: MailAccountAccess,
    /// The mailbox name to create.
    pub name: String,
}

/// Deletes a mailbox of a mail account.
#[derive(Debug, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub struct DeleteMailboxRequest {
    /// The authenticated mail account.
    pub mail_account: MailAccountAccess,
    /// The mailbox name to delete.
    pub name: String,
}

/// Renames a mailbox of a mail account.
#[derive(Debug, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub struct RenameMailboxRequest {
    /// The authenticated mail account.
    pub mail_account: MailAccountAccess,
    /// Current mailbox name.
    pub from: String,
    /// New mailbox name.
    pub to: String,
}

/// Subscribes or unsubscribes a mailbox name.
#[derive(Debug, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub struct SubscribeMailboxRequest {
    /// The authenticated mail account.
    pub mail_account: MailAccountAccess,
    /// The mailbox name.
    pub name: String,
    /// `true` to subscribe, `false` to unsubscribe.
    pub subscribed: bool,
}

/// Outcome of a mailbox management operation.
#[derive(Clone, Copy, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum MailboxMutationOutcome {
    /// The operation completed.
    Ok,
    /// A mailbox with that name already exists.
    AlreadyExists,
    /// The named mailbox does not exist.
    NotFound,
    /// The mailbox name is invalid.
    InvalidName,
    /// `INBOX` cannot be created.
    CannotCreateInbox,
    /// `INBOX` cannot be deleted.
    CannotDeleteInbox,
    /// A mailbox cannot be renamed to `INBOX`.
    CannotRenameToInbox,
}

/// Answer to a mailbox management request.
#[derive(Debug, Deserialize, Serialize)]
pub struct MailboxMutationResponse {
    /// The outcome of the operation.
    pub outcome: MailboxMutationOutcome,
}

/// How [`StoreFlagsRequest`] updates flags.
#[derive(Clone, Copy, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum FlagUpdateMode {
    /// Replace all flags with the provided set.
    Replace,
    /// Add the provided flags.
    Add,
    /// Remove the provided flags.
    Remove,
}

/// Updates flags on a set of UIDs in one mailbox.
#[derive(Debug, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub struct StoreFlagsRequest {
    /// The authenticated mail account.
    pub mail_account: MailAccountAccess,
    /// The mailbox ID.
    pub mailbox_id: String,
    /// Target UIDs in the mailbox.
    pub uids: Vec<Uid>,
    /// Update mode (`FLAGS`, `+FLAGS`, `-FLAGS`).
    pub mode: FlagUpdateMode,
    /// Whether `\Deleted` is in the argument flag list.
    pub deleted: bool,
    /// Keywords in the argument flag list.
    pub keywords: Vec<String>,
}

/// Resulting flags of one message after `STORE`.
#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize)]
pub struct StoredMessageFlags {
    /// The message's UID in the mailbox.
    pub uid: Uid,
    /// Whether `\Deleted` is set in this mailbox.
    pub deleted: bool,
    /// Persistent keywords on the message.
    pub keywords: Vec<String>,
}

/// Answer to a [`StoreFlagsRequest`].
#[derive(Debug, Deserialize, Serialize)]
pub struct StoreFlagsResponse {
    /// Whether the mailbox exists for the mail account.
    pub found: bool,
    /// The mail account's change counter after the operation.
    pub change_counter: u64,
    /// Resulting flags for each matching UID, in ascending UID order.
    pub messages: Vec<StoredMessageFlags>,
}

/// Copies or moves messages from a selected mailbox to another mailbox.
#[derive(Debug, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub struct TransferMessagesRequest {
    /// The authenticated mail account.
    pub mail_account: MailAccountAccess,
    /// The source mailbox ID.
    pub source_mailbox_id: String,
    /// The destination mailbox name.
    pub destination_name: String,
    /// Source UIDs to copy or move.
    pub uids: Vec<Uid>,
}

/// Outcome of `COPY` or `MOVE`.
#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum TransferOutcome {
    /// Messages were transferred (or the resolved set was empty).
    Completed {
        /// Destination mailbox's UIDVALIDITY.
        destination_uid_validity: u32,
        /// Source UIDs transferred, in ascending UID order.
        source_uids: Vec<Uid>,
        /// Assigned destination UIDs, paired 1-to-1 with `source_uids`.
        destination_uids: Vec<Uid>,
        /// The mail account's change counter after the operation.
        change_counter: u64,
    },
    /// The source mailbox does not exist.
    SourceNotFound,
    /// The destination mailbox does not exist.
    DestinationNotFound,
}

/// Expunges `\Deleted` messages from a mailbox.
#[derive(Debug, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub struct ExpungeMailboxRequest {
    /// The authenticated mail account.
    pub mail_account: MailAccountAccess,
    /// The mailbox ID.
    pub mailbox_id: String,
    /// Optional UID filter (`UID EXPUNGE`).
    pub uids: Option<Vec<Uid>>,
}

/// Answer to an [`ExpungeMailboxRequest`].
#[derive(Debug, Deserialize, Serialize)]
pub struct ExpungeMailboxResponse {
    /// Whether the mailbox exists.
    pub found: bool,
    /// The mail account's change counter after the operation.
    pub change_counter: u64,
    /// Expunged UIDs in ascending UID order.
    pub expunged_uids: Vec<Uid>,
}

/// Metadata sent in [`APPEND_REQUEST_HEADER`] when streaming a message to [`APPEND_MESSAGE_PATH`].
#[derive(Debug, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub struct AppendMessageRequest {
    /// The authenticated mail account.
    pub mail_account: MailAccountAccess,
    /// The destination mailbox name.
    pub mailbox_name: String,
    /// Optional internal date in seconds since the Unix epoch; defaults to now.
    pub received_at: Option<i64>,
    /// Whether `\Deleted` is initially set.
    pub deleted: bool,
    /// Initial persistent keywords.
    pub keywords: Vec<String>,
}

/// Outcome of [`APPEND_MESSAGE_PATH`].
#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum AppendOutcome {
    /// The message was appended.
    Appended {
        /// Destination mailbox's UIDVALIDITY.
        uid_validity: u32,
        /// Assigned UID in the destination mailbox.
        uid: Uid,
        /// The mail account's change counter after the append.
        change_counter: u64,
        /// Stored message size in octets.
        size: u64,
        /// Stored internal date in seconds since the Unix epoch.
        received_at: i64,
        /// Whether `\Deleted` is set.
        deleted: bool,
        /// Stored persistent keywords.
        keywords: Vec<String>,
        /// Encoded IMAP envelope and body structure.
        imap_metadata: haku_core::message::ImapMetadata,
    },
    /// The destination mailbox does not exist.
    MailboxNotFound,
    /// The message exceeds the server's size limit.
    MessageTooLarge,
}

/// Metadata and header search criteria sent to [`SEARCH_MAILBOX_PATH`].
#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum MailboxSearch {
    /// Matches every message.
    All,
    /// Matches when every child matches.
    And(Vec<MailboxSearch>),
    /// Matches when either child matches.
    Or(Box<MailboxSearch>, Box<MailboxSearch>),
    /// Matches when the child does not match.
    Not(Box<MailboxSearch>),
    /// Matches messages whose UID lies in any inclusive `(start, end)` range.
    UidRanges(Vec<(u32, u32)>),
    /// Matches messages with or without `\Deleted`.
    Deleted(bool),
    /// Matches messages with or without a keyword.
    Keyword {
        /// Keyword name.
        keyword: String,
        /// Whether the keyword must be present.
        present: bool,
    },
    /// Matches messages strictly larger than this octet count.
    Larger(u64),
    /// Matches messages strictly smaller than this octet count.
    Smaller(u64),
    /// Matches messages with `received_at < bound`.
    ReceivedBefore(i64),
    /// Matches messages with `start <= received_at < end`.
    ReceivedOn {
        /// Inclusive UTC midnight start.
        start: i64,
        /// Exclusive UTC midnight end.
        end: i64,
    },
    /// Matches messages with `received_at >= bound`.
    ReceivedSince(i64),
    /// Matches messages whose `Date` header calendar date `< date` (`YYYY-MM-DD`).
    SentBefore(String),
    /// Matches messages whose `Date` header calendar date `= date` (`YYYY-MM-DD`).
    SentOn(String),
    /// Matches messages whose `Date` header calendar date `>= date` (`YYYY-MM-DD`).
    SentSince(String),
    /// Matches messages having a header `name` whose decoded value contains `value`.
    Header {
        /// Header field name.
        name: String,
        /// Substring to match case-insensitively.
        value: String,
    },
}

/// Searches one mailbox for matching message UIDs.
#[derive(Debug, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub struct SearchMailboxRequest {
    /// The authenticated mail account.
    pub mail_account: MailAccountAccess,
    /// The mailbox ID.
    pub mailbox_id: String,
    /// Search criteria.
    pub criteria: MailboxSearch,
}

/// Answer to a [`SearchMailboxRequest`].
#[derive(Debug, Deserialize, Serialize)]
pub struct SearchMailboxResponse {
    /// Whether the mailbox exists.
    pub found: bool,
    /// Matching UIDs in ascending UID order.
    pub uids: Vec<Uid>,
}
