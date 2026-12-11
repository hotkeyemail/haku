//! Wrapper types that cannot print the values they hold, and the scrubber for SMTP reply text.

use std::fmt;

use serde::{Deserialize, Serialize};

/// Printed in place of every redacted value.
const REDACTED: &str = "[redacted]";

/// Stands for a removed secret while addresses are scrubbed. It counts as address text, so a
/// secret found inside an address leaves the address whole for the scrubber. It is a private-use
/// character, which replies lose before the secrets are looked for.
const SECRET_MARK: char = '\u{E000}';

/// Longest reply summary kept, in UTF-8 bytes.
pub const REPLY_SUMMARY_LIMIT: usize = 160;

/// A value that must never reach a log: a credential, a secret file's contents, a DKIM private
/// key, an `AUTH` payload, or a Message's headers or body.
///
/// `Debug` and `Display` print `[redacted]`, also when the wrapper is a field of a type that
/// derives `Debug`. Code that needs the value calls [`Redacted::expose`].
#[derive(Clone)]
pub struct Redacted<T>(T);

impl<T> Redacted<T> {
    /// Wraps a value that must not be printed.
    pub fn new(value: T) -> Self {
        Self(value)
    }

    /// Returns the wrapped value. Never pass the result to a log or an error message.
    pub fn expose(&self) -> &T {
        &self.0
    }
}

impl<T> fmt::Debug for Redacted<T> {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter.write_str(REDACTED)
    }
}

impl<T> fmt::Display for Redacted<T> {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter.write_str(REDACTED)
    }
}

/// An email address that prints only its domain, as `[redacted]@example.test`.
#[derive(Clone)]
pub struct RedactedEmail(String);

impl RedactedEmail {
    /// Wraps an address that must not be printed in full.
    pub fn new(address: impl Into<String>) -> Self {
        Self(address.into())
    }

    /// Returns the full address, for routing. Never pass the result to a log.
    #[must_use]
    pub fn expose(&self) -> &str {
        &self.0
    }
}

impl fmt::Debug for RedactedEmail {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter.write_str(&self.printed())
    }
}

impl fmt::Display for RedactedEmail {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter.write_str(&self.printed())
    }
}

impl RedactedEmail {
    /// The placeholder and the domain, or only the placeholder when no domain can be found.
    fn printed(&self) -> String {
        match self.0.rsplit_once('@') {
            Some((local, domain)) if !local.is_empty() && !domain.is_empty() => {
                let domain: String = domain
                    .chars()
                    .filter(|character| !character.is_control())
                    .collect();
                format!("{REDACTED}@{domain}")
            }
            _ => REDACTED.to_owned(),
        }
    }
}

/// The SMTP stage a reply belongs to, which decides whether its text may be logged.
#[derive(Clone, Copy, Debug, Deserialize, Eq, Hash, PartialEq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum ReplyStage {
    /// Reading the greeting after connecting.
    Connect,
    /// Negotiating TLS.
    Tls,
    /// Authenticating. The reply text is never logged.
    Auth,
    /// The `MAIL FROM` command.
    Mail,
    /// A `RCPT TO` command.
    Rcpt,
    /// The `DATA` command and the message body.
    Data,
    /// The reply that ends a transaction.
    FinalReply,
}

impl ReplyStage {
    /// Stable name used in delivery diagnostics.
    #[must_use]
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Connect => "connect",
            Self::Tls => "tls",
            Self::Auth => "auth",
            Self::Mail => "mail",
            Self::Rcpt => "rcpt",
            Self::Data => "data",
            Self::FinalReply => "final_reply",
        }
    }
}

/// Summarizes an SMTP reply for logs.
///
/// Returns `None` for [`ReplyStage::Auth`]. Otherwise exact occurrences of each of `secrets`, such
/// as the credentials used in the exchange, become `[redacted]`, other email-like tokens become
/// `[redacted]@domain`, control characters and newlines collapse to single spaces, invisible format
/// characters are removed, and the text is cut to [`REPLY_SUMMARY_LIMIT`] bytes without splitting a
/// character.
#[must_use]
pub fn reply_summary(stage: ReplyStage, reply: &str, secrets: &[&str]) -> Option<String> {
    if stage == ReplyStage::Auth {
        return None;
    }
    // Hidden characters go first, so they can't split a secret or an address and slip it past
    // redaction.
    let without_secrets = mark_secrets(printable(reply), secrets);
    let without_addresses = redact_email_tokens(&without_secrets).replace(SECRET_MARK, REDACTED);
    let collapsed = without_addresses
        .split_whitespace()
        .collect::<Vec<_>>()
        .join(" ");
    Some(truncate_utf8(&collapsed, REPLY_SUMMARY_LIMIT).to_owned())
}

/// The text without invisible characters or the secret mark, and with controls as spaces.
fn printable(text: &str) -> String {
    text.chars()
        .filter(|&character| !is_invisible(character) && character != SECRET_MARK)
        .map(|character| {
            if character.is_control() {
                ' '
            } else {
                character
            }
        })
        .collect()
}

/// Replaces each occurrence of a secret with [`SECRET_MARK`].
fn mark_secrets(mut text: String, secrets: &[&str]) -> String {
    let mut secrets: Vec<String> = secrets.iter().map(|secret| printable(secret)).collect();
    // Longest first, so a secret inside another one doesn't leave the rest of it behind.
    secrets.sort_by_key(|secret| std::cmp::Reverse(secret.len()));
    for secret in secrets.iter().filter(|secret| !secret.is_empty()) {
        text = text.replace(secret.as_str(), SECRET_MARK.encode_utf8(&mut [0; 4]));
    }
    text
}

/// Characters that may appear in the local part of an address (RFC 5322 `atext`, plus `.`).
fn is_local_character(character: char) -> bool {
    character.is_alphanumeric()
        || character == SECRET_MARK
        || "!#$%&'*+-/=?^_`{|}~.".contains(character)
}

/// Characters that may appear in a domain name.
fn is_domain_character(character: char) -> bool {
    character.is_alphanumeric() || matches!(character, '-' | '.' | SECRET_MARK)
}

/// Zero-width and bidirectional format characters, which can hide or reorder text in a log line.
fn is_invisible(character: char) -> bool {
    matches!(
        character,
        '\u{200B}'..='\u{200F}' | '\u{202A}'..='\u{202E}' | '\u{2060}'..='\u{2064}' | '\u{2066}'..='\u{206F}' | '\u{FEFF}'
    )
}

/// Replaces each `local@domain` and `<local@domain>` with `[redacted]@domain`.
fn redact_email_tokens(text: &str) -> String {
    let chars: Vec<char> = text.chars().collect();
    let mut output = String::with_capacity(text.len());
    // Everything before `copied` is already in `output`.
    let mut copied = 0;
    let mut search_from = 0;
    while let Some(offset) = chars[search_from..]
        .iter()
        .position(|&character| character == '@')
    {
        let at = search_from + offset;
        let local_start = quoted_local_start(&chars, copied, at).unwrap_or_else(|| {
            chars[..at]
                .iter()
                .rposition(|&character| !is_local_character(character))
                .map_or(0, |index| index + 1)
                .max(copied)
        });
        let domain_end = address_literal_end(&chars, at).unwrap_or_else(|| {
            let mut end = at + 1;
            while end < chars.len() && is_domain_character(chars[end]) {
                end += 1;
            }
            while end > at + 1 && chars[end - 1] == '.' {
                end -= 1;
            }
            end
        });
        let is_address = local_start < at
            && domain_end > at + 1
            && (chars[at + 1].is_alphanumeric() || matches!(chars[at + 1], '[' | SECRET_MARK));
        if !is_address {
            search_from = at + 1;
            continue;
        }
        let bracketed = local_start > copied
            && chars[local_start - 1] == '<'
            && chars.get(domain_end) == Some(&'>');
        let (token_start, token_end) = if bracketed {
            (local_start - 1, domain_end + 1)
        } else {
            (local_start, domain_end)
        };
        output.extend(&chars[copied..token_start]);
        output.push_str(REDACTED);
        output.push('@');
        output.extend(&chars[at + 1..domain_end]);
        copied = token_end;
        search_from = token_end;
    }
    output.extend(&chars[copied..]);
    output
}

/// Where a quoted local part (`"some user"@domain`, RFC 5321) ending just before `at` starts.
fn quoted_local_start(chars: &[char], copied: usize, at: usize) -> Option<usize> {
    let closing = at
        .checked_sub(1)
        .filter(|&index| index > copied && chars[index] == '"')?;
    chars[copied..closing]
        .iter()
        .rposition(|&character| character == '"')
        .map(|index| copied + index)
}

/// Where an address literal (`local@[192.0.2.1]`, RFC 5321) starting just after `at` ends.
fn address_literal_end(chars: &[char], at: usize) -> Option<usize> {
    if chars.get(at + 1) != Some(&'[') {
        return None;
    }
    chars[at + 1..]
        .iter()
        .position(|&character| character == ']')
        .map(|index| at + 1 + index + 1)
}

/// The longest prefix of `text` that fits in `limit` bytes without splitting a character.
fn truncate_utf8(text: &str, limit: usize) -> &str {
    let mut end = limit.min(text.len());
    while !text.is_char_boundary(end) {
        end -= 1;
    }
    &text[..end]
}

#[cfg(test)]
mod tests {
    use super::{REPLY_SUMMARY_LIMIT, Redacted, RedactedEmail, ReplyStage, reply_summary};

    const SENTINEL: &str = "sentinel-body-7f3a";

    #[derive(Debug)]
    #[expect(
        dead_code,
        reason = "the fields exist to be printed through the containing Debug"
    )]
    struct Containing {
        body: Redacted<Vec<u8>>,
        password: Redacted<String>,
        recipient: RedactedEmail,
    }

    #[test]
    fn wrapped_value_is_still_available_to_code() {
        let wrapped = Redacted::new(SENTINEL.to_owned());
        assert_eq!(wrapped.expose(), SENTINEL);
    }

    #[test]
    fn wrapped_value_prints_as_placeholder() {
        let wrapped = Redacted::new(SENTINEL.as_bytes().to_vec());
        assert_eq!(format!("{wrapped}"), "[redacted]");
        assert_eq!(format!("{wrapped:?}"), "[redacted]");
    }

    #[test]
    fn containing_debug_output_never_shows_wrapped_values() {
        let containing = Containing {
            body: Redacted::new(SENTINEL.as_bytes().to_vec()),
            password: Redacted::new(SENTINEL.to_owned()),
            recipient: RedactedEmail::new(format!("{SENTINEL}@recipient.test")),
        };
        let printed = format!("{containing:?}");
        assert!(!printed.contains(SENTINEL), "{printed}");
        assert!(printed.contains("[redacted]@recipient.test"), "{printed}");
    }

    #[test]
    fn email_prints_only_its_domain() {
        let address = RedactedEmail::new(format!("{SENTINEL}@recipient.test"));
        assert_eq!(address.to_string(), "[redacted]@recipient.test");
        assert_eq!(format!("{address:?}"), "[redacted]@recipient.test");
        assert_eq!(address.expose(), format!("{SENTINEL}@recipient.test"));
    }

    #[test]
    fn email_without_a_domain_prints_only_the_placeholder() {
        let address = RedactedEmail::new(format!("{SENTINEL}@"));
        assert_eq!(address.to_string(), "[redacted]");
        assert!(!RedactedEmail::new(SENTINEL).to_string().contains(SENTINEL));
    }

    #[test]
    fn permanent_rejection_names_no_recipient_local_part() {
        let reply = format!("550 5.1.1 <{SENTINEL}@recipient.test>");
        let summary = reply_summary(ReplyStage::Rcpt, &reply, &[]).unwrap_or_default();
        assert_eq!(summary, "550 5.1.1 [redacted]@recipient.test");
        assert!(!summary.contains(SENTINEL));
    }

    #[test]
    fn no_stage_except_auth_leaks_a_sentinel_address() {
        let reply = format!("451 4.4.2 {SENTINEL}@recipient.test lost <{SENTINEL}@b.test>");
        for stage in [
            ReplyStage::Connect,
            ReplyStage::Tls,
            ReplyStage::Mail,
            ReplyStage::Rcpt,
            ReplyStage::Data,
            ReplyStage::FinalReply,
        ] {
            let summary = reply_summary(stage, &reply, &[]).unwrap_or_default();
            assert!(!summary.contains(SENTINEL), "{stage:?}: {summary}");
        }
    }

    #[test]
    fn invisible_characters_cannot_split_an_address_past_redaction() {
        for reply in [
            format!("550 5.1.1 <{SENTINEL}\u{200B}@recipient.test>"),
            format!("550 5.1.1 {SENTINEL}@\u{200B}recipient.test"),
            "550 5.1.1 sen\u{200B}tinel-body-7f3a@recipient.test".to_owned(),
        ] {
            let summary = reply_summary(ReplyStage::Rcpt, &reply, &[]).unwrap_or_default();
            assert!(!summary.contains(SENTINEL), "{summary}");
            assert!(!summary.contains("tinel-body"), "{summary}");
        }
    }

    #[test]
    fn quoted_local_parts_and_address_literals_are_redacted() {
        let quoted = format!("550 5.1.1 <\"{SENTINEL} user\"@recipient.test> unknown");
        assert_eq!(
            reply_summary(ReplyStage::Rcpt, &quoted, &[]).as_deref(),
            Some("550 5.1.1 [redacted]@recipient.test unknown")
        );
        let literal = format!("550 5.1.1 <{SENTINEL}@[192.0.2.1]> unknown");
        assert_eq!(
            reply_summary(ReplyStage::Rcpt, &literal, &[]).as_deref(),
            Some("550 5.1.1 [redacted]@[192.0.2.1] unknown")
        );
    }

    #[test]
    fn auth_reply_is_never_summarized() {
        let reply = format!("535 5.7.8 {SENTINEL} rejected");
        assert_eq!(reply_summary(ReplyStage::Auth, &reply, &[]), None);
    }

    #[test]
    fn scrubs_bare_and_bracketed_addresses_and_keeps_punctuation() {
        let summary = reply_summary(ReplyStage::Data, "to a@x.test and <b@y.test>. Thanks", &[]);
        assert_eq!(
            summary.as_deref(),
            Some("to [redacted]@x.test and [redacted]@y.test. Thanks")
        );
    }

    #[test]
    fn leaves_ordinary_reply_text_alone() {
        assert_eq!(
            reply_summary(ReplyStage::Connect, "421 4.7.0 try again later", &[]).as_deref(),
            Some("421 4.7.0 try again later")
        );
    }

    #[test]
    fn collapses_newlines_and_control_characters_to_one_space() {
        let summary = reply_summary(ReplyStage::FinalReply, "250 first\r\n250 second\x07\n", &[]);
        assert_eq!(summary.as_deref(), Some("250 first 250 second"));
    }

    #[test]
    fn strips_invisible_format_characters() {
        let summary = reply_summary(ReplyStage::FinalReply, "ok\u{200B}ay\u{202E}!", &[]);
        assert_eq!(summary.as_deref(), Some("okay!"));
    }

    #[test]
    fn truncates_on_a_character_boundary() {
        // Each "é" is two UTF-8 bytes, so the limit falls exactly between characters.
        let reply = "é".repeat(REPLY_SUMMARY_LIMIT);
        let summary = reply_summary(ReplyStage::FinalReply, &reply, &[]).unwrap_or_default();
        assert_eq!(summary.len(), REPLY_SUMMARY_LIMIT);
        assert!(summary.chars().all(|character| character == 'é'));
    }

    #[test]
    fn truncation_never_splits_a_multibyte_character() {
        // A three-byte character straddles the limit, so it must be dropped whole.
        let reply = format!("{}€", "a".repeat(REPLY_SUMMARY_LIMIT - 1));
        let summary = reply_summary(ReplyStage::FinalReply, &reply, &[]).unwrap_or_default();
        assert_eq!(summary, "a".repeat(REPLY_SUMMARY_LIMIT - 1));
    }
}
