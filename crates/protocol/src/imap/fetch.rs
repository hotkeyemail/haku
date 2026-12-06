//! `FETCH` items and their responses.
//!
//! Message sections are written as literals borrowed from the stored
//! message, never copied into an encoded response: `imap-codec` encodes
//! whole values in memory, so a 25 MiB `BODY[]` through it would hold the
//! message twice. Only the small structured items, `ENVELOPE` and
//! `BODYSTRUCTURE`, go through its encoder.

use std::num::NonZeroU32;

use imap_codec::{ResponseCodec, encode::Encoder};
use imap_types::{
    core::Vec1,
    fetch::{MacroOrMessageDataItemNames, MessageDataItem, MessageDataItemName, Part, Section},
    response::{Data, Response},
};
use mail_parser::{Message, MessageParser, MessagePart, MessageRef};

use super::{FetchTarget, mailbox, structure};

/// A piece of a response: either encoded here or borrowed from the message.
#[derive(Clone, Debug, Eq, PartialEq)]
pub enum Chunk<'m> {
    /// Bytes encoded for this response.
    Owned(Vec<u8>),
    /// Bytes of the stored message, written as they are.
    Borrowed(&'m [u8]),
}

impl Chunk<'_> {
    /// The bytes to write.
    #[must_use]
    pub fn as_bytes(&self) -> &[u8] {
        match self {
            Self::Owned(bytes) => bytes,
            Self::Borrowed(bytes) => bytes,
        }
    }
}

/// One untagged `FETCH` response, written chunk by chunk.
#[derive(Clone, Debug, Default, Eq, PartialEq)]
pub struct FetchResponse<'m> {
    /// The chunks in the order they are written.
    pub chunks: Vec<Chunk<'m>>,
}

impl<'m> FetchResponse<'m> {
    /// Octets this response allocated itself, beyond what it borrows from the message.
    #[must_use]
    pub fn owned_len(&self) -> usize {
        self.chunks
            .iter()
            .map(|chunk| match chunk {
                Chunk::Owned(bytes) => bytes.len(),
                Chunk::Borrowed(_) => 0,
            })
            .sum()
    }

    /// Joins the chunks, for tests and small responses.
    #[must_use]
    pub fn to_vec(&self) -> Vec<u8> {
        self.chunks
            .iter()
            .flat_map(|chunk| chunk.as_bytes().iter().copied())
            .collect()
    }

    fn text(&mut self, text: &str) {
        if let Some(Chunk::Owned(bytes)) = self.chunks.last_mut() {
            bytes.extend_from_slice(text.as_bytes());
        } else {
            self.chunks.push(Chunk::Owned(text.as_bytes().to_vec()));
        }
    }

    fn bytes(&mut self, chunk: Chunk<'m>) {
        self.extend([chunk]);
    }
}

impl<'m> Extend<Chunk<'m>> for FetchResponse<'m> {
    fn extend<I: IntoIterator<Item = Chunk<'m>>>(&mut self, chunks: I) {
        for chunk in chunks {
            match chunk {
                Chunk::Owned(bytes) => {
                    if let Some(Chunk::Owned(last)) = self.chunks.last_mut() {
                        last.extend_from_slice(&bytes);
                    } else {
                        self.chunks.push(Chunk::Owned(bytes));
                    }
                }
                Chunk::Borrowed(bytes) => self.chunks.push(Chunk::Borrowed(bytes)),
            }
        }
    }
}

/// A requested item the session cannot answer.
#[derive(Debug)]
pub(super) struct UnsupportedFetchItem;

/// The items of one `FETCH` command.
#[derive(Debug)]
pub(super) struct FetchItems {
    items: Vec<Item>,
}

#[derive(Debug)]
enum Item {
    Uid,
    Flags,
    InternalDate,
    Size,
    Envelope,
    Body,
    BodyStructure,
    Section {
        /// The name the response uses, such as `BODY[HEADER]` or `RFC822`.
        name: String,
        section: SectionPath,
        partial: Option<(u32, NonZeroU32)>,
        marks_seen: bool,
    },
}

/// A body section (RFC 3501 section 6.4.5) inside the part at `part`.
#[derive(Debug)]
struct SectionPath {
    part: Vec<NonZeroU32>,
    kind: SectionKind,
}

#[derive(Debug)]
enum SectionKind {
    /// The whole message, or the body of the part.
    Full,
    Header,
    HeaderFields {
        names: Vec<Vec<u8>>,
        not: bool,
    },
    Text,
    Mime,
}

impl FetchItems {
    pub(super) fn new(
        names: MacroOrMessageDataItemNames<'_>,
        uid: bool,
    ) -> Result<Self, UnsupportedFetchItem> {
        let names = match names {
            MacroOrMessageDataItemNames::Macro(fetch_macro) => fetch_macro
                .expand()
                .into_iter()
                .map(|name| Item::new(&name))
                .collect::<Result<Vec<_>, _>>()?,
            MacroOrMessageDataItemNames::MessageDataItemNames(names) => {
                names.iter().map(Item::new).collect::<Result<Vec<_>, _>>()?
            }
        };
        let mut items = Vec::with_capacity(names.len() + 1);
        // UID FETCH always reports the UID (RFC 3501 section 6.4.8).
        if uid && !names.iter().any(|item| matches!(item, Item::Uid)) {
            items.push(Item::Uid);
        }
        items.extend(names);
        Ok(Self { items })
    }

    pub(super) fn needs_content(&self, target: &FetchTarget) -> bool {
        self.items.iter().any(|item| item.needs_content(target))
    }

    pub(super) fn marks_seen(&self) -> bool {
        self.items.iter().any(Item::marks_seen)
    }

    pub(super) fn render<'m>(
        &self,
        target: &FetchTarget,
        content: Option<&'m [u8]>,
        read_only: bool,
    ) -> FetchResponse<'m> {
        let content = content.unwrap_or_default();
        let parsed = self
            .items
            .iter()
            .any(Item::needs_structure)
            .then(|| MessageParser::new().parse(content))
            .flatten();
        let implicit_seen = !read_only && self.marks_seen() && !target.message.has_seen();
        let mut keywords = target.message.keywords.clone();
        if implicit_seen {
            keywords.push("$seen".to_owned());
        }
        let mut response = FetchResponse::default();
        response.text(&format!("* {} FETCH (", target.sequence));
        for (index, item) in self.items.iter().enumerate() {
            if index > 0 {
                response.text(" ");
            }
            item.render(&mut response, target, content, parsed.as_ref(), &keywords);
        }
        if implicit_seen && !self.items.iter().any(|item| matches!(item, Item::Flags)) {
            if !self.items.is_empty() {
                response.text(" ");
            }
            response.text(&format!(
                "FLAGS ({})",
                mailbox::format_flags(target.message.deleted, &keywords)
            ));
        }
        response.text(")\r\n");
        response
    }
}

impl Item {
    fn new(name: &MessageDataItemName<'_>) -> Result<Self, UnsupportedFetchItem> {
        Ok(match name {
            MessageDataItemName::Uid => Self::Uid,
            MessageDataItemName::Flags => Self::Flags,
            MessageDataItemName::InternalDate => Self::InternalDate,
            MessageDataItemName::Rfc822Size => Self::Size,
            MessageDataItemName::Envelope => Self::Envelope,
            MessageDataItemName::Body => Self::Body,
            MessageDataItemName::BodyStructure => Self::BodyStructure,
            MessageDataItemName::Rfc822 => Self::whole("RFC822", SectionKind::Full, true),
            MessageDataItemName::Rfc822Header => {
                Self::whole("RFC822.HEADER", SectionKind::Header, false)
            }
            MessageDataItemName::Rfc822Text => Self::whole("RFC822.TEXT", SectionKind::Text, true),
            MessageDataItemName::BodyExt {
                section,
                partial,
                peek,
            } => {
                let section = SectionPath::new(section.as_ref());
                Self::Section {
                    name: format!("BODY[{}]", section.label()),
                    section,
                    partial: *partial,
                    marks_seen: !*peek,
                }
            }
            MessageDataItemName::Binary { .. } | MessageDataItemName::BinarySize { .. } => {
                return Err(UnsupportedFetchItem);
            }
        })
    }

    fn whole(name: &str, kind: SectionKind, marks_seen: bool) -> Self {
        Self::Section {
            name: name.to_owned(),
            section: SectionPath {
                part: Vec::new(),
                kind,
            },
            partial: None,
            marks_seen,
        }
    }

    fn marks_seen(&self) -> bool {
        matches!(
            self,
            Self::Section {
                marks_seen: true,
                ..
            }
        )
    }

    fn needs_content(&self, target: &FetchTarget) -> bool {
        match self {
            Self::Uid | Self::Flags | Self::InternalDate | Self::Size => false,
            Self::Envelope => target.message.envelope.is_none(),
            Self::BodyStructure => target.message.body_structure.is_none(),
            Self::Body | Self::Section { .. } => true,
        }
    }

    fn needs_structure(&self) -> bool {
        match self {
            Self::Uid | Self::Flags | Self::InternalDate | Self::Size => false,
            Self::Section { section, .. } => !section.is_root_only(),
            Self::Envelope | Self::Body | Self::BodyStructure => true,
        }
    }

    fn render<'m>(
        &self,
        response: &mut FetchResponse<'m>,
        target: &FetchTarget,
        content: &'m [u8],
        parsed: Option<&Message<'_>>,
        keywords: &[String],
    ) {
        match self {
            Self::Uid => response.text(&format!("UID {}", target.message.uid)),
            Self::Flags => response.text(&format!(
                "FLAGS ({})",
                mailbox::format_flags(target.message.deleted, keywords)
            )),
            Self::InternalDate => response.text(&format!(
                "INTERNALDATE \"{}\"",
                internal_date(target.message.received_at)
            )),
            Self::Size => response.text(&format!("RFC822.SIZE {}", target.message.size)),
            Self::Envelope if target.message.envelope.is_some() => {
                response.extend([Chunk::Owned(
                    target.message.envelope.clone().unwrap_or_default(),
                )]);
            }
            Self::BodyStructure if target.message.body_structure.is_some() => {
                response.extend([Chunk::Owned(
                    target.message.body_structure.clone().unwrap_or_default(),
                )]);
            }
            Self::Envelope => {
                let envelope = parsed.map(|message| structure::envelope(&message.root()));
                encoded_item(
                    response,
                    target.sequence,
                    MessageDataItem::Envelope(envelope.unwrap_or_else(structure::empty_envelope)),
                );
            }
            Self::Body | Self::BodyStructure => {
                let extensible = matches!(self, Self::BodyStructure);
                let body = structure::body_structure(parsed.map(Message::root_part), extensible);
                let item = if extensible {
                    MessageDataItem::BodyStructure(body)
                } else {
                    MessageDataItem::Body(body)
                };
                encoded_item(response, target.sequence, item);
            }
            Self::Section {
                name,
                section,
                partial,
                ..
            } => {
                let data = section.extract(content, parsed);
                let data = if let Some((origin, count)) = partial {
                    response.text(&format!("{name}<{origin}>"));
                    data.slice(*origin, count.get())
                } else {
                    response.text(name);
                    data
                };
                response.text(&format!(" {{{}}}\r\n", data.as_bytes().len()));
                response.bytes(data);
            }
        }
    }
}

impl SectionPath {
    fn new(section: Option<&Section<'_>>) -> Self {
        let (part, kind) = match section {
            None => (None, SectionKind::Full),
            Some(Section::Part(part)) => (Some(part), SectionKind::Full),
            Some(Section::Header(part)) => (part.as_ref(), SectionKind::Header),
            Some(Section::HeaderFields(part, names)) => (
                part.as_ref(),
                SectionKind::HeaderFields {
                    names: names
                        .as_ref()
                        .iter()
                        .map(|name| name.as_ref().to_vec())
                        .collect(),
                    not: false,
                },
            ),
            Some(Section::HeaderFieldsNot(part, names)) => (
                part.as_ref(),
                SectionKind::HeaderFields {
                    names: names
                        .as_ref()
                        .iter()
                        .map(|name| name.as_ref().to_vec())
                        .collect(),
                    not: true,
                },
            ),
            Some(Section::Text(part)) => (part.as_ref(), SectionKind::Text),
            Some(Section::Mime(part)) => (Some(part), SectionKind::Mime),
        };
        Self {
            part: part.map_or_else(Vec::new, |Part(numbers)| numbers.as_ref().to_vec()),
            kind,
        }
    }

    fn is_root_only(&self) -> bool {
        self.part.is_empty()
    }

    fn label(&self) -> String {
        let mut label = self
            .part
            .iter()
            .map(ToString::to_string)
            .collect::<Vec<_>>()
            .join(".");
        let specifier = match &self.kind {
            SectionKind::Full => String::new(),
            SectionKind::Header => "HEADER".to_owned(),
            SectionKind::Text => "TEXT".to_owned(),
            SectionKind::Mime => "MIME".to_owned(),
            SectionKind::HeaderFields { names, not } => format!(
                "HEADER.FIELDS{} ({})",
                if *not { ".NOT" } else { "" },
                names
                    .iter()
                    .map(|name| String::from_utf8_lossy(name).into_owned())
                    .collect::<Vec<_>>()
                    .join(" ")
            ),
        };
        if !label.is_empty() && !specifier.is_empty() {
            label.push('.');
        }
        label.push_str(&specifier);
        label
    }

    fn extract<'m>(&self, content: &'m [u8], parsed: Option<&Message<'_>>) -> Chunk<'m> {
        if self.part.is_empty() {
            self.extract_root(content)
        } else {
            self.extract_part(content, parsed)
        }
    }

    fn extract_root<'m>(&self, content: &'m [u8]) -> Chunk<'m> {
        let (header, text) = split_header(content);
        match &self.kind {
            SectionKind::Full => Chunk::Borrowed(content),
            SectionKind::Header => Chunk::Borrowed(header),
            SectionKind::Text => Chunk::Borrowed(text),
            SectionKind::HeaderFields { names, not } => {
                Chunk::Owned(header_fields(header, names, *not))
            }
            // MIME needs a part number, so the parser rejects it here.
            SectionKind::Mime => Chunk::Owned(Vec::new()),
        }
    }

    fn extract_part<'m>(&self, content: &'m [u8], parsed: Option<&Message<'_>>) -> Chunk<'m> {
        let Some(part) = parsed.and_then(|message| find_part(&message.root(), &self.part)) else {
            return Chunk::Owned(Vec::new());
        };
        match &self.kind {
            SectionKind::Full => rebase(content, part.raw_body()),
            SectionKind::Mime => rebase(content, part.raw_headers()),
            SectionKind::Header => Self::extract_header(content, &part),
            SectionKind::Text => Self::extract_text(content, &part),
            SectionKind::HeaderFields { names, not } => {
                Self::extract_header_fields(content, &part, names, *not)
            }
        }
    }

    fn extract_header<'m>(content: &'m [u8], part: &MessagePart<'_>) -> Chunk<'m> {
        let Some(nested) = part.nested() else {
            return Chunk::Owned(Vec::new());
        };
        let root = nested.root_part();
        rebase(content, root.raw_headers())
    }

    fn extract_text<'m>(content: &'m [u8], part: &MessagePart<'_>) -> Chunk<'m> {
        let Some(nested) = part.nested() else {
            return Chunk::Owned(Vec::new());
        };
        let root = nested.root_part();
        rebase(content, root.raw_body())
    }

    fn extract_header_fields<'m>(
        _content: &'m [u8],
        part: &MessagePart<'_>,
        names: &[Vec<u8>],
        not: bool,
    ) -> Chunk<'m> {
        let Some(nested) = part.nested() else {
            return Chunk::Owned(Vec::new());
        };
        let root = nested.root_part();
        Chunk::Owned(header_fields(root.raw_headers(), names, not))
    }
}

impl Chunk<'_> {
    /// The partial range `<origin.count>`, truncated at the end of the data.
    fn slice(self, origin: u32, count: u32) -> Self {
        let range = |length: usize| {
            let start = usize::try_from(origin).unwrap_or(usize::MAX).min(length);
            let end = start
                .saturating_add(usize::try_from(count).unwrap_or(usize::MAX))
                .min(length);
            start..end
        };
        match self {
            Self::Borrowed(bytes) => Self::Borrowed(&bytes[range(bytes.len())]),
            Self::Owned(bytes) => Self::Owned(bytes[range(bytes.len())].to_vec()),
        }
    }
}

/// Borrows `bytes` from `content` when it lies inside it; parts decoded by the parser are copied.
fn rebase<'m>(content: &'m [u8], bytes: &[u8]) -> Chunk<'m> {
    let start = (bytes.as_ptr() as usize).wrapping_sub(content.as_ptr() as usize);
    match content.get(start..start.wrapping_add(bytes.len())) {
        Some(borrowed) if borrowed.as_ptr() == bytes.as_ptr() => Chunk::Borrowed(borrowed),
        Some(_) | None => Chunk::Owned(bytes.to_vec()),
    }
}

/// Finds the part a section number names (RFC 3501 section 6.4.5).
fn find_part<'m>(message: &MessageRef<'m>, numbers: &[NonZeroU32]) -> Option<MessagePart<'m>> {
    let (first, rest) = numbers.split_first()?;
    let root = message.root_part();
    let index = usize::try_from(first.get() - 1).ok()?;
    let part = if root.is_multipart() {
        root.children().nth(index)?
    } else if index == 0 {
        // A message that is not multipart has only part 1, its body.
        root
    } else {
        return None;
    };
    if rest.is_empty() {
        return Some(part);
    }
    if part.is_multipart() {
        let mut current = part;
        for number in rest {
            let index = usize::try_from(number.get() - 1).ok()?;
            current = current.children().nth(index)?;
        }
        Some(current)
    } else {
        find_part(&part.nested()?, rest)
    }
}

/// Splits a message at the blank line, which belongs to the header.
fn split_header(content: &[u8]) -> (&[u8], &[u8]) {
    let end = content
        .windows(4)
        .position(|window| window == b"\r\n\r\n")
        .map(|position| position + 4)
        .or_else(|| {
            content
                .windows(2)
                .position(|window| window == b"\n\n")
                .map(|position| position + 2)
        })
        .unwrap_or(content.len());
    content.split_at(end)
}

/// The header fields named (or, with `not`, not named), followed by the blank line.
fn header_fields(header: &[u8], names: &[Vec<u8>], not: bool) -> Vec<u8> {
    let mut selected = Vec::new();
    let mut include = false;
    for line in header.split_inclusive(|&byte| byte == b'\n') {
        if line == b"\r\n" || line == b"\n" {
            break;
        }
        if !line.starts_with(b" ") && !line.starts_with(b"\t") {
            let name = line
                .split(|&byte| byte == b':')
                .next()
                .unwrap_or_default()
                .trim_ascii();
            include = names.iter().any(|wanted| wanted.eq_ignore_ascii_case(name)) != not;
        }
        if include {
            selected.extend_from_slice(line);
        }
    }
    selected.extend_from_slice(b"\r\n");
    selected
}

/// Encodes one structured item with `imap-codec`, keeping only the item's own text.
fn encoded_item(response: &mut FetchResponse<'_>, sequence: NonZeroU32, item: MessageDataItem<'_>) {
    let encoded = ResponseCodec::default()
        .encode(&Response::Data(Data::Fetch {
            seq: sequence,
            items: Vec1::from(item),
        }))
        .dump();
    let prefix = format!("* {sequence} FETCH (");
    let item = encoded
        .strip_prefix(prefix.as_bytes())
        .and_then(|rest| rest.strip_suffix(b")\r\n"))
        .unwrap_or_default();
    response.extend([Chunk::Owned(item.to_vec())]);
}

/// Formats seconds since the Unix epoch as an IMAP `date-time` in UTC.
pub(super) fn internal_date(seconds: i64) -> String {
    crate::imap::date::internal_date(seconds)
}

/// Computes encoded IMAP metadata once for a newly delivered message.
#[must_use]
pub fn message_metadata(content: &[u8]) -> haku_core::message::ImapMetadata {
    let parsed = MessageParser::new().parse(content);
    let envelope = parsed
        .as_ref()
        .map_or_else(structure::empty_envelope, |message| {
            structure::envelope(&message.root())
        });
    let body = structure::body_structure(parsed.as_ref().map(Message::root_part), true);
    let sequence = NonZeroU32::MIN;
    let mut envelope_response = FetchResponse::default();
    encoded_item(
        &mut envelope_response,
        sequence,
        MessageDataItem::Envelope(envelope),
    );
    let mut body_response = FetchResponse::default();
    encoded_item(
        &mut body_response,
        sequence,
        MessageDataItem::BodyStructure(body),
    );
    haku_core::message::ImapMetadata {
        envelope: envelope_response.to_vec(),
        body_structure: body_response.to_vec(),
    }
}

#[cfg(test)]
mod tests {
    use super::{internal_date, split_header};

    #[test]
    fn internal_date_is_utc() {
        assert_eq!(internal_date(0), "01-Jan-1970 00:00:00 +0000");
        assert_eq!(internal_date(1_764_892_800), "05-Dec-2025 00:00:00 +0000");
        assert_eq!(
            internal_date(951_782_400 + 3661),
            "29-Feb-2000 01:01:01 +0000"
        );
    }

    #[test]
    fn header_keeps_the_blank_line() {
        assert_eq!(
            split_header(b"A: 1\r\n\r\nbody"),
            (&b"A: 1\r\n\r\n"[..], &b"body"[..])
        );
        assert_eq!(split_header(b"A: 1\r\n"), (&b"A: 1\r\n"[..], &b""[..]));
    }
}
