//! Recognising a message that a sender delivers again after a partial failure.

use sha2::{Digest, Sha256};

/// Header fields that differ between delivery attempts, so they do not identify the message.
const TRACE_FIELDS: [&[u8]; 3] = [b"received", b"return-path", b"authentication-results"];

/// A hash of a message that ignores the trace fields added on each delivery attempt.
///
/// Two attempts at delivering the same message have the same fingerprint even
/// when each passed through relays that prepended their own `Received` fields.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct DeliveryFingerprint(String);

impl DeliveryFingerprint {
    /// Fingerprints a raw message.
    #[must_use]
    pub fn of(message: &[u8]) -> Self {
        const HEX: &[u8; 16] = b"0123456789abcdef";
        let mut hasher = Sha256::new();
        let mut rest = message;
        let mut skipping = false;
        while let Some(line) = next_line(rest) {
            rest = &rest[line.len()..];
            if line == b"\r\n" || line == b"\n" {
                hasher.update(line);
                break;
            }
            let continuation = line
                .first()
                .is_some_and(|&byte| byte == b' ' || byte == b'\t');
            if !continuation {
                skipping = is_trace_field(line);
            }
            if !skipping {
                hasher.update(line);
            }
        }
        hasher.update(rest);
        Self(
            hasher
                .finalize()
                .iter()
                .flat_map(|byte| [HEX[usize::from(byte >> 4)], HEX[usize::from(byte & 0xf)]])
                .map(char::from)
                .collect(),
        )
    }

    /// Returns the fingerprint for storage in the instance database.
    #[must_use]
    pub fn as_str(&self) -> &str {
        &self.0
    }
}

/// The next line including its terminator, or the unterminated remainder.
fn next_line(bytes: &[u8]) -> Option<&[u8]> {
    if bytes.is_empty() {
        return None;
    }
    let end = bytes
        .iter()
        .position(|&byte| byte == b'\n')
        .map_or(bytes.len(), |index| index + 1);
    bytes.get(..end)
}

fn is_trace_field(line: &[u8]) -> bool {
    line.iter()
        .position(|&byte| byte == b':')
        .is_some_and(|colon| {
            let name = line[..colon].trim_ascii();
            TRACE_FIELDS
                .iter()
                .any(|field| name.eq_ignore_ascii_case(field))
        })
}

#[cfg(test)]
mod tests {
    use super::DeliveryFingerprint;

    const MESSAGE: &[u8] = b"Subject: hi\r\nMessage-ID: <1@x>\r\n\r\nbody\r\n";

    #[test]
    fn trace_fields_added_on_retry_are_ignored() {
        let retried = b"Return-Path: <a@x>\r\nReceived: from relay\r\n\tby mx; Mon, 1 Jan 2024\r\n\
                        RECEIVED: from origin\r\nSubject: hi\r\nMessage-ID: <1@x>\r\n\r\nbody\r\n";
        assert_eq!(
            DeliveryFingerprint::of(MESSAGE),
            DeliveryFingerprint::of(retried)
        );
    }

    #[test]
    fn other_headers_and_the_body_change_the_fingerprint() {
        let other_header = b"Subject: hello\r\nMessage-ID: <1@x>\r\n\r\nbody\r\n";
        let other_body = b"Subject: hi\r\nMessage-ID: <1@x>\r\n\r\nbody2\r\n";
        let received_in_body = b"Subject: hi\r\nMessage-ID: <1@x>\r\n\r\nReceived: x\r\n";
        let fingerprint = DeliveryFingerprint::of(MESSAGE);
        assert_ne!(fingerprint, DeliveryFingerprint::of(other_header));
        assert_ne!(fingerprint, DeliveryFingerprint::of(other_body));
        assert_ne!(
            DeliveryFingerprint::of(b"Subject: hi\r\nMessage-ID: <1@x>\r\n\r\n"),
            DeliveryFingerprint::of(received_in_body)
        );
    }

    #[test]
    fn authentication_results_added_on_retry_are_ignored() {
        let first = b"Subject: hi\r\nMessage-ID: <1@x>\r\n\r\nbody\r\n";
        let retried = b"Authentication-Results: mx; spf=pass\r\nSubject: hi\r\nMessage-ID: <1@x>\r\n\r\nbody\r\n";
        assert_eq!(
            DeliveryFingerprint::of(first),
            DeliveryFingerprint::of(retried)
        );
    }
}
