//! Parsing for RFC 8621 `EmailSubmission` creation and its envelope.

use haku_core::{
    email_address::EmailAddress,
    submission::{SubmissionRejection, add_recipient, validate_sender},
};
use mail_parser::{HeaderName, MessageParser};
use serde::Deserialize;
use serde_json::{Map, Value};

use super::set::SetError;

/// EmailSubmission/set arguments including the post-acceptance Email changes.
#[derive(Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct SubmissionSetArguments {
    /// Mail Account receiving the Submissions.
    pub account_id: String,
    /// Required Mail Account state.
    pub if_in_state: Option<String>,
    /// Submissions keyed by creation ID.
    pub create: Option<Map<String, Value>>,
    /// Patches to existing Submissions.
    pub update: Option<Map<String, Value>>,
    /// Submissions the client wishes to delete.
    pub destroy: Option<Vec<String>>,
    /// Patches to source Emails, keyed by Submission creation reference.
    pub on_success_update_email: Option<Map<String, Value>>,
    /// Submission creation references whose source Emails should be deleted.
    pub on_success_destroy_email: Option<Vec<String>>,
}

impl std::fmt::Debug for SubmissionSetArguments {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        formatter
            .debug_struct("SubmissionSetArguments")
            .finish_non_exhaustive()
    }
}

/// One client request to submit a stored Email.
#[derive(Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct SubmissionCreate {
    /// The Identity selected by the client.
    pub identity_id: String,
    /// The Email to send.
    pub email_id: String,
    /// The explicit SMTP envelope, when supplied.
    pub envelope: Option<Envelope>,
}

impl std::fmt::Debug for SubmissionCreate {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        formatter
            .debug_struct("SubmissionCreate")
            .finish_non_exhaustive()
    }
}

/// Client-supplied return path and recipient addresses.
#[derive(Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct Envelope {
    mail_from: EnvelopeAddress,
    rcpt_to: Vec<EnvelopeAddress>,
}

impl std::fmt::Debug for Envelope {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        formatter.debug_struct("Envelope").finish_non_exhaustive()
    }
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct EnvelopeAddress {
    email: String,
    parameters: Option<Map<String, Value>>,
}

/// A JMAP envelope refusal, including the addresses the client needs to fix.
pub enum EnvelopeError {
    /// The common sending rules refused the request.
    Refused(SubmissionRejection),
    /// The recipients that failed SMTP mailbox validation.
    InvalidRecipients(Vec<String>),
    /// An unsupported or ambiguous envelope field.
    InvalidProperties(SetError),
}

impl std::fmt::Debug for EnvelopeError {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::Refused(reason) => formatter.debug_tuple("Refused").field(reason).finish(),
            Self::InvalidRecipients(_) => formatter.write_str("InvalidRecipients([redacted])"),
            Self::InvalidProperties(error) => formatter
                .debug_tuple("InvalidProperties")
                .field(error)
                .finish(),
        }
    }
}

/// Resolves explicit or derived recipients using the authenticated Identity as the return path.
///
/// # Errors
///
/// Refuses a disallowed explicit sender, unsupported parameters and invalid recipients.
pub fn envelope_recipients(
    envelope: Option<&Envelope>,
    source: &[u8],
    identity: &EmailAddress,
) -> Result<Vec<EmailAddress>, EnvelopeError> {
    if let Some(envelope) = envelope {
        validate_sender(&envelope.mail_from.email, identity)
            .map_err(|_refusal| EnvelopeError::Refused(SubmissionRejection::ForbiddenMailFrom))?;
        if std::iter::once(&envelope.mail_from)
            .chain(&envelope.rcpt_to)
            .any(|address| {
                address
                    .parameters
                    .as_ref()
                    .is_some_and(|params| !params.is_empty())
            })
        {
            return Err(EnvelopeError::InvalidProperties(
                SetError::invalid_properties(
                    ["envelope"],
                    "SMTP submission extensions are unavailable",
                ),
            ));
        }
        return recipients(
            envelope
                .rcpt_to
                .iter()
                .map(|address| address.email.as_str()),
        );
    }

    let message = MessageParser::new()
        .parse_headers(source)
        .ok_or(EnvelopeError::Refused(SubmissionRejection::ForbiddenFrom))?;
    let headers = message.headers();
    let mut sender = headers.all(HeaderName::Sender);
    if let Some(header) = sender.next() {
        let single = header
            .value()
            .as_address()
            .is_some_and(|addresses| !addresses.has_groups() && addresses.mailboxes().count() == 1);
        if !single || sender.next().is_some() {
            return Err(EnvelopeError::InvalidProperties(SetError::invalid_email(
                "expected one Sender address",
            )));
        }
    }
    // A permitted Sender or From matches the only Identity. RFC 8621 §7
    // uses that same Identity's address as the fallback for a disallowed sender.
    let lists = [HeaderName::To, HeaderName::Cc, HeaderName::Bcc]
        .into_iter()
        .flat_map(|name| headers.all(name))
        .filter_map(|header| header.value().as_address());
    recipients(lists.flat_map(|list| list.mailboxes()).map(|address| {
        address
            .address()
            .or_else(|| address.name())
            .unwrap_or_default()
    }))
}

fn recipients<'a>(
    addresses: impl Iterator<Item = &'a str>,
) -> Result<Vec<EmailAddress>, EnvelopeError> {
    let mut valid = Vec::new();
    let mut invalid = Vec::new();
    let mut over_limit = false;
    for address in addresses {
        match add_recipient(&mut valid, address) {
            Ok(()) => {}
            Err(SubmissionRejection::InvalidAddress) => invalid.push(address.to_owned()),
            Err(SubmissionRejection::TooManyRecipients) => over_limit = true,
            Err(reason) => return Err(EnvelopeError::Refused(reason)),
        }
    }
    if !invalid.is_empty() {
        return Err(EnvelopeError::InvalidRecipients(invalid));
    }
    if over_limit {
        return Err(EnvelopeError::Refused(
            SubmissionRejection::TooManyRecipients,
        ));
    }
    if valid.is_empty() {
        return Err(EnvelopeError::Refused(SubmissionRejection::NoRecipients));
    }
    Ok(valid)
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn one_invalid_recipient_refuses_an_otherwise_valid_envelope()
    -> Result<(), Box<dyn std::error::Error>> {
        let identity = "sender@example.test".parse()?;
        let source = b"From: sender@example.test\r\nTo: valid@example.net\r\nCc: literal@[192.0.2.1]\r\n\r\nTest\r\n";
        let result = envelope_recipients(None, source, &identity);
        assert!(
            matches!(result, Err(EnvelopeError::InvalidRecipients(addresses)) if addresses == ["literal@[192.0.2.1]"])
        );
        let envelope = serde_json::from_value(json!({
            "mailFrom": {"email": "sender@example.test"},
            "rcptTo": [{"email": "valid@example.net"}, {"email": "invalid"}],
        }))?;
        let result = envelope_recipients(Some(&envelope), source, &identity);
        assert!(
            matches!(result, Err(EnvelopeError::InvalidRecipients(addresses)) if addresses == ["invalid"])
        );
        Ok(())
    }

    #[test]
    fn distinct_recipient_limit_preserves_case_in_local_parts()
    -> Result<(), Box<dyn std::error::Error>> {
        let identity = "sender@example.test".parse()?;
        let mut recipients = (0..100)
            .map(|id| json!({"email": format!("user{id}@example.net")}))
            .collect::<Vec<_>>();
        recipients.push(json!({"email": "user0@EXAMPLE.net"}));
        let explicit = |recipients: &[Value]| {
            serde_json::from_value::<Envelope>(json!({
                "mailFrom": {"email": "sender@EXAMPLE.test"},
                "rcptTo": recipients,
            }))
        };
        let envelope = explicit(&recipients)?;
        assert_eq!(
            envelope_recipients(Some(&envelope), b"", &identity)
                .map(|addresses| addresses.len())
                .ok(),
            Some(100)
        );
        recipients.push(json!({"email": "User0@example.net"}));
        let envelope = explicit(&recipients)?;
        assert!(matches!(
            envelope_recipients(Some(&envelope), b"", &identity),
            Err(EnvelopeError::Refused(
                SubmissionRejection::TooManyRecipients
            ))
        ));
        Ok(())
    }
}
