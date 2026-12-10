//! Parse Worker metadata without consuming the Message stream.

use axum::http::{HeaderMap, StatusCode, header};
use haku_core::email_address::EmailAddress;
use haku_delivery::relay::{
    ATTEMPT_ID_HEADER, DESTINATION_DOMAIN_HEADER, EIGHT_BIT_BODY_HEADER, ENVELOPE_SENDER_HEADER,
    JOB_ID_HEADER, MAX_ENVELOPE_BYTES, MAX_RECIPIENTS, RECIPIENTS_HEADER, SUBMISSION_ID_HEADER,
};
use haku_telemetry::redact::Redacted;

use crate::destination::DnsName;

/// Envelope and correlation headers, counted together for the HTTP request limit.
const ENVELOPE_HEADERS: [&str; 7] = [
    ENVELOPE_SENDER_HEADER,
    DESTINATION_DOMAIN_HEADER,
    RECIPIENTS_HEADER,
    EIGHT_BIT_BODY_HEADER,
    SUBMISSION_ID_HEADER,
    JOB_ID_HEADER,
    ATTEMPT_ID_HEADER,
];
/// The colon, space and CRLF framing each envelope header line.
const HEADER_LINE_OVERHEAD: usize = 4;
/// Bound the opaque correlation tokens before copying them into logs and the response.
const MAX_ID_BYTES: usize = 128;

pub(super) struct Delivery {
    pub(super) envelope: Redacted<Envelope>,
    pub(super) destination: DnsName,
    pub(super) submission_id: String,
    pub(super) job_id: String,
    pub(super) attempt_id: String,
    pub(super) length: u64,
    pub(super) has_8bit_body: bool,
}

pub(super) struct Envelope {
    pub(super) sender: Option<EmailAddress>,
    pub(super) recipients: Vec<EmailAddress>,
}

impl Delivery {
    pub(super) fn parse(headers: &HeaderMap, body_limit: u64) -> Result<Self, StatusCode> {
        if envelope_bytes(headers) > MAX_ENVELOPE_BYTES {
            return Err(StatusCode::PAYLOAD_TOO_LARGE);
        }
        let length = message_length(headers)?;
        if length > body_limit {
            return Err(StatusCode::PAYLOAD_TOO_LARGE);
        }
        let destination = single(headers, DESTINATION_DOMAIN_HEADER)?
            .parse::<DnsName>()
            .map_err(|_error| StatusCode::BAD_REQUEST)?;
        let envelope = Envelope::parse(headers, &destination)?;
        let has_8bit_body = single(headers, EIGHT_BIT_BODY_HEADER)?
            .parse::<bool>()
            .map_err(|_error| StatusCode::BAD_REQUEST)?;
        Ok(Self {
            envelope: Redacted::new(envelope),
            destination,
            submission_id: id(headers, SUBMISSION_ID_HEADER)?,
            job_id: id(headers, JOB_ID_HEADER)?,
            attempt_id: id(headers, ATTEMPT_ID_HEADER)?,
            length,
            has_8bit_body,
        })
    }
}

impl Envelope {
    fn parse(headers: &HeaderMap, destination: &DnsName) -> Result<Self, StatusCode> {
        let recipients = single(headers, RECIPIENTS_HEADER)?;
        let addresses = recipients.split(',');
        if addresses.clone().count() > MAX_RECIPIENTS {
            return Err(StatusCode::PAYLOAD_TOO_LARGE);
        }
        let recipients = addresses
            .map(|recipient| recipient.trim().parse::<EmailAddress>())
            .collect::<Result<Vec<_>, _>>()
            .map_err(|_error| StatusCode::BAD_REQUEST)?;
        if !recipients
            .iter()
            .all(|recipient| recipient.domain() == destination.as_str())
        {
            return Err(StatusCode::BAD_REQUEST);
        }
        let sender = match single(headers, ENVELOPE_SENDER_HEADER)? {
            "<>" => None,
            sender => Some(sender.parse().map_err(|_error| StatusCode::BAD_REQUEST)?),
        };
        Ok(Self { sender, recipients })
    }
}

fn message_length(headers: &HeaderMap) -> Result<u64, StatusCode> {
    if headers.contains_key(header::TRANSFER_ENCODING) {
        return Err(StatusCode::BAD_REQUEST);
    }
    single(headers, header::CONTENT_LENGTH.as_str())?
        .parse()
        .map_err(|_error| StatusCode::BAD_REQUEST)
}

fn envelope_bytes(headers: &HeaderMap) -> usize {
    ENVELOPE_HEADERS
        .into_iter()
        .map(|name| {
            headers
                .get_all(name)
                .iter()
                .map(|value| name.len() + HEADER_LINE_OVERHEAD + value.as_bytes().len())
                .sum::<usize>()
        })
        .sum()
}

fn single<'a>(headers: &'a HeaderMap, name: &str) -> Result<&'a str, StatusCode> {
    let mut values = headers.get_all(name).iter();
    let value = values.next().ok_or(StatusCode::BAD_REQUEST)?;
    if values.next().is_some() {
        return Err(StatusCode::BAD_REQUEST);
    }
    value.to_str().map_err(|_error| StatusCode::BAD_REQUEST)
}

fn id(headers: &HeaderMap, name: &str) -> Result<String, StatusCode> {
    let value = single(headers, name)?;
    if value.is_empty()
        || value.len() > MAX_ID_BYTES
        || !value
            .bytes()
            .all(|byte| byte.is_ascii_alphanumeric() || b"-_.".contains(&byte))
    {
        return Err(StatusCode::BAD_REQUEST);
    }
    Ok(value.to_owned())
}
