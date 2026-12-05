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
