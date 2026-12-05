//! Mailbox names, listings and the snapshot a selected mailbox is served from.

use std::num::NonZeroU32;

use haku_core::message::Uid;
use imap_codec::{ResponseCodec, encode::Encoder};
use imap_types::{
    core::QuotedChar,
    mailbox::{ListMailbox, Mailbox},
    response::{Data, Response},
    sequence::{Sequence, SequenceSet},
    status::{StatusDataItem, StatusDataItemName},
};

use super::FetchTarget;

/// The hierarchy delimiter in mailbox names.
const DELIMITER: char = '/';

/// What a mailbox holds when it is selected or its status is read.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct MailboxSnapshot {
    /// The host's opaque mailbox ID, passed back in fetch requests.
    pub id: String,
    /// The mailbox's UIDVALIDITY.
    pub uid_validity: NonZeroU32,
    /// The UID the next message will get.
    pub uid_next: NonZeroU32,
    /// The persisted change counter of the mail account at this snapshot.
    pub change_counter: u64,
    /// The mailbox's messages in ascending UID order.
    pub messages: Vec<MessageSummary>,
}

/// What a mailbox snapshot knows about one message.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct MessageSummary {
    /// The message's UID in the mailbox.
    pub uid: Uid,
    /// Size of the stored message in octets.
    pub size: u64,
    /// When the message was received, in seconds since the Unix epoch.
    pub received_at: i64,
}

/// The answer to an [`Event::ReadMailbox`](super::Event::ReadMailbox).
#[derive(Clone, Debug, Eq, PartialEq)]
pub enum MailboxRead {
    /// The mail account has the mailbox.
    Found(MailboxSnapshot),
    /// The mail account has no mailbox with that name.
    NotFound,
    /// The mailbox could not be read; the client should retry.
    Unavailable,
}

impl MailboxSnapshot {
    /// Resolves a sequence set to the messages it names, ignoring numbers that name none.
    pub(super) fn resolve(&self, set: &SequenceSet, uid: bool) -> Vec<FetchTarget> {
        let targets = self
            .messages
            .iter()
            .zip(1..)
            .filter_map(|(message, sequence)| {
                NonZeroU32::new(sequence).map(|sequence| FetchTarget {
                    sequence,
                    message: *message,
                })
            });
        let Some(last) = self.messages.last() else {
            return Vec::new();
        };
        let largest = if uid {
            NonZeroU32::new(last.uid.get())
        } else {
            u32::try_from(self.messages.len())
                .ok()
                .and_then(NonZeroU32::new)
        };
        let Some(largest) = largest else {
            return Vec::new();
        };
        // A UID range can span billions of values while naming only a few messages.
        let ranges: Vec<_> = set
            .0
            .as_ref()
            .iter()
            .map(|sequence| match sequence {
                Sequence::Single(value) => {
                    let value = value.expand(largest).get();
                    value..=value
                }
                Sequence::Range(first, last) => {
                    let first = first.expand(largest).get();
                    let last = last.expand(largest).get();
                    first.min(last)..=first.max(last)
                }
            })
            .collect();
        targets
            .filter(|target| {
                let key = if uid {
                    target.message.uid.get()
                } else {
                    target.sequence.get()
                };
                ranges.iter().any(|range| range.contains(&key))
            })
            .collect()
    }
}

/// Returns a mailbox name in Haku's form, with INBOX in capitals.
pub(super) fn name(mailbox: &Mailbox<'_>) -> Option<String> {
    match mailbox {
        Mailbox::Inbox => Some("INBOX".to_owned()),
        Mailbox::Other(other) => std::str::from_utf8(other.as_ref()).ok().map(str::to_owned),
    }
}

/// A `LIST` or `LSUB` reference and pattern (RFC 3501 section 6.3.8).
#[derive(Debug)]
pub(super) struct ListPattern {
    pub(super) command: &'static str,
    pattern: Vec<u8>,
}

impl ListPattern {
    pub(super) fn new(
        command: &'static str,
        reference: &Mailbox<'_>,
        wildcard: &ListMailbox<'_>,
    ) -> Self {
        let mut pattern = match reference {
            Mailbox::Inbox => b"INBOX".to_vec(),
            Mailbox::Other(other) => other.as_ref().to_vec(),
        };
        pattern.extend_from_slice(match wildcard {
            ListMailbox::Token(token) => token.as_ref(),
            ListMailbox::String(string) => string.as_ref(),
        });
        Self { command, pattern }
    }

    /// An empty pattern asks only for the hierarchy delimiter.
    pub(super) fn is_delimiter_query(&self) -> bool {
        self.pattern.is_empty()
    }

    pub(super) fn matches(&self, name: &str) -> bool {
        // INBOX is case-insensitive (RFC 3501 section 5.1).
        let name = name.as_bytes();
        if name.eq_ignore_ascii_case(b"INBOX") && self.pattern.eq_ignore_ascii_case(b"INBOX") {
            return true;
        }
        wildcard_match(&self.pattern, name)
    }
}

/// `*` matches anything, `%` anything but the delimiter.
fn wildcard_match(pattern: &[u8], name: &[u8]) -> bool {
    match pattern.split_first() {
        None => name.is_empty(),
        Some((b'*', rest)) => (0..=name.len()).any(|skip| wildcard_match(rest, &name[skip..])),
        Some((b'%', rest)) => (0..=name.len())
            .take_while(|&skip| skip == 0 || name[skip - 1] != DELIMITER as u8)
            .any(|skip| wildcard_match(rest, &name[skip..])),
        Some((byte, rest)) => name
            .split_first()
            .is_some_and(|(first, name)| first == byte && wildcard_match(rest, name)),
    }
}

pub(super) fn list_response(command: &str, name: &str) -> Vec<u8> {
    let Ok(mailbox) = Mailbox::try_from(name) else {
        return Vec::new();
    };
    let delimiter = QuotedChar::try_from(DELIMITER).ok();
    let data = if command == "LSUB" {
        Data::Lsub {
            items: Vec::new(),
            delimiter,
            mailbox,
        }
    } else {
        Data::List {
            items: Vec::new(),
            delimiter,
            mailbox,
        }
    };
    ResponseCodec::default()
        .encode(&Response::Data(data))
        .dump()
}

pub(super) fn delimiter_response(command: &str) -> Vec<u8> {
    format!("* {command} (\\Noselect) \"{DELIMITER}\" \"\"\r\n").into_bytes()
}

pub(super) fn status_response(
    name: &str,
    snapshot: &MailboxSnapshot,
    names: &[StatusDataItemName],
) -> Vec<u8> {
    let messages = u32::try_from(snapshot.messages.len()).unwrap_or(u32::MAX);
    let items: Vec<StatusDataItem> = names
        .iter()
        .filter_map(|name| match name {
            StatusDataItemName::Messages => Some(StatusDataItem::Messages(messages)),
            StatusDataItemName::Recent => Some(StatusDataItem::Recent(0)),
            StatusDataItemName::UidNext => Some(StatusDataItem::UidNext(snapshot.uid_next)),
            StatusDataItemName::UidValidity => {
                Some(StatusDataItem::UidValidity(snapshot.uid_validity))
            }
            // No message has been seen yet: flags are not stored.
            StatusDataItemName::Unseen => Some(StatusDataItem::Unseen(messages)),
            StatusDataItemName::Deleted => Some(StatusDataItem::Deleted(0)),
            StatusDataItemName::DeletedStorage => None,
        })
        .collect();
    let Ok(mailbox) = Mailbox::try_from(name) else {
        return Vec::new();
    };
    ResponseCodec::default()
        .encode(&Response::Data(Data::Status {
            mailbox,
            items: items.into(),
        }))
        .dump()
}
