//! Shared validation and byte preparation for outbound Messages.

use std::fmt;

use haku_core::{
    email_address::EmailAddress,
    submission::{SubmissionRejection, validate_sender},
};
use mail_parser::{Address, HeaderName, MessageParser};

/// The pre-signing copy of a Message for delivery.
pub struct PreparedMessage {
    /// Message bytes with top-level Bcc removed and a final CRLF.
    pub bytes: Vec<u8>,
    /// Whether delivery requires 8BITMIME for the body.
    pub has_8bit_body: bool,
}

impl fmt::Debug for PreparedMessage {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter
            .debug_struct("PreparedMessage")
            .field("has_8bit_body", &self.has_8bit_body)
            .finish_non_exhaustive()
    }
}

/// Validates From and prepares a copy without Bcc, prefixed with any trusted trace headers.
///
/// # Errors
///
/// Returns a refusal unless the source has only CRLF line endings and there is exactly one From
/// field with one matching Mail Account address.
pub fn prepare_submission(
    mail_account: &EmailAddress,
    source: &[u8],
    trace_headers: &[u8],
) -> Result<PreparedMessage, SubmissionRejection> {
    // A bare CR or LF could end DATA early at a lenient receiver (SMTP smuggling), so the
    // source is refused rather than normalized. This runs before trace headers or a DKIM
    // signature exist, on exactly the bytes the sender supplied.
    if has_bare_line_ending(source) {
        return Err(SubmissionRejection::BareLineEnding);
    }
    let message = MessageParser::new()
        .parse_headers(source)
        .ok_or(SubmissionRejection::ForbiddenFrom)?;
    let headers = message.headers();
    let mut from = headers.all(HeaderName::From);
    let Some(addresses) = from.next().and_then(|header| header.value().as_address()) else {
        return Err(SubmissionRejection::ForbiddenFrom);
    };
    let mut addresses = addresses.iter();
    let Some(Address::Mailbox(sender)) = addresses.next() else {
        return Err(SubmissionRejection::ForbiddenFrom);
    };
    if from.next().is_some() || addresses.next().is_some() {
        return Err(SubmissionRejection::ForbiddenFrom);
    }
    validate_sender(sender.address().unwrap_or_default(), mail_account)
        .map_err(|_reason| SubmissionRejection::ForbiddenFrom)?;

    let mut bytes = Vec::with_capacity(trace_headers.len() + source.len());
    bytes.extend_from_slice(trace_headers);
    let mut start = 0;
    for header in headers.all(HeaderName::Bcc) {
        bytes.extend_from_slice(&source[start..header.offset_field() as usize]);
        start = header.offset_end() as usize;
    }
    bytes.extend_from_slice(&source[start..]);
    ensure_final_crlf(&mut bytes);
    Ok(PreparedMessage {
        bytes,
        has_8bit_body: !source[message.root_part().offset_body() as usize..].is_ascii(),
    })
}

/// Makes the final CRLF part of the bytes before signing or storage (RFC 5321 §4.1.1.4).
pub fn ensure_final_crlf(bytes: &mut Vec<u8>) {
    if !bytes.ends_with(b"\r\n") {
        bytes.extend_from_slice(b"\r\n");
    }
}

/// Whether the bytes hold a CR not followed by LF or an LF not preceded by CR.
#[must_use]
pub fn has_bare_line_ending(bytes: &[u8]) -> bool {
    let mut previous_cr = false;
    for &byte in bytes {
        match (previous_cr, byte) {
            (true, b'\n') => previous_cr = false,
            (true, _) | (false, b'\n') => return true,
            (false, byte) => previous_cr = byte == b'\r',
        }
    }
    previous_cr
}
