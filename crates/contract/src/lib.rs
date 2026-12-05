//! Internal Compute API contract.

use std::{fmt, str::FromStr};

use secrecy::SecretString;
use serde::{Deserialize, Serialize};

/// The control-plane operation for creating a mail account.
pub const CREATE_MAIL_ACCOUNT_PATH: &str = "/internal/mail-accounts";

/// An ASCII dot-atom mail address with a canonical lowercase domain.
#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(try_from = "String", into = "String")]
pub struct EmailAddress(String);

/// The address is outside the supported SMTP mailbox syntax.
#[derive(Debug, thiserror::Error)]
#[error("invalid mail account address")]
pub struct InvalidEmailAddress;

impl EmailAddress {
    /// Returns the canonical domain used for platform routing.
    #[must_use]
    pub fn domain(&self) -> &str {
        self.0.rsplit_once('@').map_or("", |(_, domain)| domain)
    }

    /// Returns the address for storage or transport.
    #[must_use]
    pub fn as_str(&self) -> &str {
        &self.0
    }
}

impl fmt::Display for EmailAddress {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter.write_str(self.as_str())
    }
}

impl From<EmailAddress> for String {
    fn from(address: EmailAddress) -> Self {
        address.0
    }
}

impl TryFrom<String> for EmailAddress {
    type Error = InvalidEmailAddress;

    fn try_from(address: String) -> Result<Self, Self::Error> {
        address.parse()
    }
}

impl FromStr for EmailAddress {
    type Err = InvalidEmailAddress;

    fn from_str(address: &str) -> Result<Self, Self::Err> {
        // RFC 5321 limits a path to 256 octets including the angle brackets.
        const MAX_ADDRESS_LENGTH: usize = 254;
        const MAX_LOCAL_PART_LENGTH: usize = 64;
        let (local_part, domain) = address.split_once('@').ok_or(InvalidEmailAddress)?;
        if address.len() > MAX_ADDRESS_LENGTH
            || local_part.len() > MAX_LOCAL_PART_LENGTH
            || !local_part.split('.').all(|atom| {
                !atom.is_empty()
                    && atom.bytes().all(|byte| {
                        byte.is_ascii_alphanumeric() || b"!#$%&'*+-/=?^_`{|}~".contains(&byte)
                    })
            })
            || !domain.split('.').all(valid_domain_label)
        {
            return Err(InvalidEmailAddress);
        }
        Ok(Self(format!(
            "{local_part}@{}",
            domain.to_ascii_lowercase()
        )))
    }
}

/// RFC 1035 labels are limited to 63 octets.
const MAX_DOMAIN_LABEL_LENGTH: usize = 63;

fn valid_domain_label(label: &str) -> bool {
    !label.is_empty()
        && label.len() <= MAX_DOMAIN_LABEL_LENGTH
        && !label.starts_with('-')
        && !label.ends_with('-')
        && label
            .bytes()
            .all(|byte| byte.is_ascii_alphanumeric() || byte == b'-')
}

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
