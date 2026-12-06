//! Mailbox names, listings and the snapshot a selected mailbox is served from.

use std::{collections::BTreeSet, num::NonZeroU32};

use haku_core::message::Uid;
use imap_codec::{ResponseCodec, encode::Encoder};
use imap_types::{
    core::QuotedChar,
    flag::{Flag, FlagNameAttribute},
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
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct MessageSummary {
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

impl MessageSummary {
    /// Whether the message has the `\Seen` flag (`$seen` keyword).
    #[must_use]
    pub fn has_seen(&self) -> bool {
        self.keywords
            .iter()
            .any(|keyword| keyword.eq_ignore_ascii_case("$seen"))
    }
}

/// One entry in a mail account's IMAP subscription list.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct SubscribedMailbox {
    /// The subscribed mailbox name.
    pub name: String,
    /// Whether an active mailbox with this name currently exists.
    pub selectable: bool,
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
                    needs_content: false,
                    message: message.clone(),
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

/// Returns a mailbox name in Haku's form, with INBOX prefix in capitals and no trailing slash.
pub(super) fn name(mailbox: &Mailbox<'_>) -> Option<String> {
    let raw = match mailbox {
        Mailbox::Inbox => return Some("INBOX".to_owned()),
        Mailbox::Other(other) => std::str::from_utf8(other.as_ref()).ok()?,
    };
    let trimmed = raw.strip_suffix(DELIMITER).unwrap_or(raw);
    if let Some(rest) = trimmed
        .get(..5)
        .filter(|head| head.eq_ignore_ascii_case("INBOX"))
        .map(|_| &trimmed[5..])
        && (rest.is_empty() || rest.starts_with(DELIMITER))
    {
        return Some(format!("INBOX{rest}"));
    }
    Some(trimmed.to_owned())
}

/// Translates IMAP flags into `(deleted, keywords)` for storage.
pub(super) fn parse_flags(flags: &[Flag<'_>]) -> (bool, Vec<String>) {
    let mut deleted = false;
    let mut keywords = Vec::new();
    for flag in flags {
        match flag {
            Flag::Answered => push_unique_keyword(&mut keywords, "$answered"),
            Flag::Deleted => deleted = true,
            Flag::Draft => push_unique_keyword(&mut keywords, "$draft"),
            Flag::Flagged => push_unique_keyword(&mut keywords, "$flagged"),
            Flag::Seen => push_unique_keyword(&mut keywords, "$seen"),
            Flag::Keyword(atom) => {
                if let Ok(name) = std::str::from_utf8(atom.as_ref().as_bytes()) {
                    push_unique_keyword(&mut keywords, name);
                }
            }
            Flag::Extension(_) => {}
        }
    }
    (deleted, keywords)
}

fn push_unique_keyword(keywords: &mut Vec<String>, candidate: &str) {
    if !keywords
        .iter()
        .any(|existing| existing.eq_ignore_ascii_case(candidate))
    {
        keywords.push(candidate.to_owned());
    }
}

/// Formats `(deleted, keywords)` as an IMAP flag list body (without outer parentheses).
pub(super) fn format_flags(deleted: bool, keywords: &[String]) -> String {
    let mut flags = Vec::with_capacity(keywords.len() + usize::from(deleted));
    let mut custom = Vec::new();
    let mut answered = false;
    let mut flagged = false;
    let mut seen = false;
    let mut draft = false;
    for keyword in keywords {
        match keyword.to_ascii_lowercase().as_str() {
            "$answered" => answered = true,
            "$flagged" => flagged = true,
            "$seen" => seen = true,
            "$draft" => draft = true,
            _ => custom.push(keyword.as_str()),
        }
    }
    if answered {
        flags.push("\\Answered");
    }
    if flagged {
        flags.push("\\Flagged");
    }
    if deleted {
        flags.push("\\Deleted");
    }
    if seen {
        flags.push("\\Seen");
    }
    if draft {
        flags.push("\\Draft");
    }
    custom.sort_unstable();
    flags.extend(custom);
    flags.join(" ")
}

/// Collects all distinct flag names present in a mailbox snapshot for `SELECT`'s `* FLAGS`.
pub(super) fn mailbox_flags(snapshot: &MailboxSnapshot) -> String {
    let mut flags = vec![
        "\\Answered".to_owned(),
        "\\Flagged".to_owned(),
        "\\Deleted".to_owned(),
        "\\Seen".to_owned(),
        "\\Draft".to_owned(),
    ];
    let mut custom = BTreeSet::new();
    for message in &snapshot.messages {
        for keyword in &message.keywords {
            match keyword.to_ascii_lowercase().as_str() {
                "$answered" | "$flagged" | "$seen" | "$draft" => {}
                _ => {
                    custom.insert(keyword.clone());
                }
            }
        }
    }
    flags.extend(custom);
    flags.join(" ")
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

    pub(super) fn ends_with_percent(&self) -> bool {
        self.pattern.last() == Some(&b'%')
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

pub(super) fn lsub_responses(pattern: &ListPattern, entries: &[SubscribedMailbox]) -> Vec<Vec<u8>> {
    let mut responses = Vec::new();
    let mut emitted = BTreeSet::new();
    for entry in entries {
        if pattern.matches(&entry.name) && emitted.insert(entry.name.clone()) {
            let items = if entry.selectable {
                Vec::new()
            } else {
                vec![FlagNameAttribute::Noselect]
            };
            responses.push(encode_lsub(items, &entry.name));
        }
    }
    if pattern.ends_with_percent() {
        for entry in entries {
            if let Some(parent) = matching_hierarchy_parent(pattern, &entry.name)
                && emitted.insert(parent.clone())
            {
                responses.push(encode_lsub(vec![FlagNameAttribute::Noselect], &parent));
            }
        }
    }
    responses
}

fn matching_hierarchy_parent(pattern: &ListPattern, name: &str) -> Option<String> {
    for (index, ch) in name.char_indices() {
        if ch == DELIMITER {
            let prefix = &name[..index];
            if pattern.matches(prefix) {
                return Some(prefix.to_owned());
            }
        }
    }
    None
}

fn encode_lsub(items: Vec<FlagNameAttribute<'static>>, name: &str) -> Vec<u8> {
    let Ok(mailbox) = Mailbox::try_from(name) else {
        return Vec::new();
    };
    ResponseCodec::default()
        .encode(&Response::Data(Data::Lsub {
            items,
            delimiter: QuotedChar::try_from(DELIMITER).ok(),
            mailbox,
        }))
        .dump()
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
    let unseen = u32::try_from(
        snapshot
            .messages
            .iter()
            .filter(|message| !message.has_seen())
            .count(),
    )
    .unwrap_or(u32::MAX);
    let deleted = u32::try_from(
        snapshot
            .messages
            .iter()
            .filter(|message| message.deleted)
            .count(),
    )
    .unwrap_or(u32::MAX);
    let items: Vec<StatusDataItem> = names
        .iter()
        .filter_map(|name| match name {
            StatusDataItemName::Messages => Some(StatusDataItem::Messages(messages)),
            StatusDataItemName::Recent => Some(StatusDataItem::Recent(0)),
            StatusDataItemName::UidNext => Some(StatusDataItem::UidNext(snapshot.uid_next)),
            StatusDataItemName::UidValidity => {
                Some(StatusDataItem::UidValidity(snapshot.uid_validity))
            }
            StatusDataItemName::Unseen => Some(StatusDataItem::Unseen(unseen)),
            StatusDataItemName::Deleted => Some(StatusDataItem::Deleted(deleted)),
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
