//! `ENVELOPE` and `BODYSTRUCTURE` from a parsed message (RFC 3501 section 7.4.2).

use imap_types::{
    body::{
        BasicFields, Body, BodyStructure, Disposition, MultiPartExtensionData,
        SinglePartExtensionData, SpecificFields,
    },
    core::{IString, Literal, NString, Quoted, Vec1},
    envelope::{Address, Envelope},
};
use mail_parser::{AddressList, ContentType, MessagePart, MessageRef};

/// Builds the envelope from the message's own header fields.
pub(super) fn envelope(message: &MessageRef<'_>) -> Envelope<'static> {
    let headers = message.headers();
    let raw = |name: &str| nstring(headers.get(name).map(|header| unfold(header.raw_value())));
    let from = addresses(message.from());
    // Sender and Reply-To default to From (RFC 3501 section 7.4.2).
    let sender = match message.sender() {
        Some(sender) => addresses(Some(sender)),
        None => from.clone(),
    };
    let reply_to = match message.reply_to() {
        Some(reply_to) => addresses(Some(reply_to)),
        None => from.clone(),
    };
    Envelope {
        date: raw("Date"),
        subject: raw("Subject"),
        from,
        sender,
        reply_to,
        to: addresses(message.to()),
        cc: addresses(message.cc()),
        bcc: addresses(message.bcc()),
        in_reply_to: raw("In-Reply-To"),
        message_id: raw("Message-ID"),
    }
}

/// The envelope of a message that could not be parsed.
pub(super) fn empty_envelope() -> Envelope<'static> {
    Envelope {
        date: NString(None),
        subject: NString(None),
        from: Vec::new(),
        sender: Vec::new(),
        reply_to: Vec::new(),
        to: Vec::new(),
        cc: Vec::new(),
        bcc: Vec::new(),
        in_reply_to: NString(None),
        message_id: NString(None),
    }
}

/// Builds the body structure; `extensible` adds the extension data of `BODYSTRUCTURE`.
pub(super) fn body_structure(
    part: Option<MessagePart<'_>>,
    extensible: bool,
) -> BodyStructure<'static> {
    match part {
        Some(part) => structure(&part, extensible),
        None => single(text_body(Vec::new(), 0, 0), extensible, None),
    }
}

fn structure(part: &MessagePart<'_>, extensible: bool) -> BodyStructure<'static> {
    let content_type = part.content_type();
    if part.is_multipart() {
        return structure_multipart(part, extensible, content_type);
    }
    structure_single(part, extensible, content_type)
}

fn structure_multipart(
    part: &MessagePart<'_>,
    extensible: bool,
    content_type: Option<ContentType<'_>>,
) -> BodyStructure<'static> {
    let children: Vec<BodyStructure<'static>> = part
        .children()
        .map(|child| structure(&child, extensible))
        .collect();
    let Some(bodies) = Vec1::try_from(children).ok() else {
        return single(text_body(Vec::new(), 0, 0), extensible, None);
    };
    BodyStructure::Multi {
        bodies,
        subtype: istring(
            &content_type
                .as_ref()
                .and_then(ContentType::subtype)
                .unwrap_or("mixed")
                .to_ascii_uppercase(),
        ),
        extension_data: extensible.then(|| MultiPartExtensionData {
            parameter_list: parameters(content_type.as_ref()),
            tail: Some(disposition(part)),
        }),
    }
}

fn structure_single(
    part: &MessagePart<'_>,
    extensible: bool,
    content_type: Option<ContentType<'_>>,
) -> BodyStructure<'static> {
    let raw_body = part.raw_body();
    let size = u32::try_from(raw_body.len()).unwrap_or(u32::MAX);
    let lines = u32::try_from(memchr::memchr_iter(b'\n', raw_body).count()).unwrap_or(u32::MAX);
    let main_type = content_type
        .as_ref()
        .map_or("text", ContentType::ctype)
        .to_ascii_uppercase();
    let subtype = content_type
        .as_ref()
        .and_then(ContentType::subtype)
        .map_or_else(
            || {
                if main_type == "TEXT" {
                    "PLAIN".to_owned()
                } else {
                    String::new()
                }
            },
            str::to_ascii_uppercase,
        );
    let mut parameter_list = parameters(content_type.as_ref());
    if main_type == "TEXT" && parameter_list.is_empty() {
        parameter_list.push((istring("charset"), istring("us-ascii")));
    }
    let basic = BasicFields {
        parameter_list,
        id: nstring(part.content_id().map(|id| format!("<{id}>").into_bytes())),
        description: nstring(
            part.content_description()
                .map(|text| text.as_bytes().to_vec()),
        ),
        content_transfer_encoding: istring(part.content_transfer_encoding().unwrap_or("7bit")),
        size,
    };
    let specific = specific_fields(&main_type, &subtype, lines, part, extensible);
    single(Body { basic, specific }, extensible, Some(part))
}

fn specific_fields(
    main_type: &str,
    subtype: &str,
    lines: u32,
    part: &MessagePart<'_>,
    extensible: bool,
) -> SpecificFields<'static> {
    match (main_type, part.nested()) {
        ("MESSAGE", Some(nested)) if subtype == "RFC822" || subtype == "GLOBAL" => {
            SpecificFields::Message {
                envelope: Box::new(envelope(&nested)),
                body_structure: Box::new(structure(&nested.root_part(), extensible)),
                number_of_lines: lines,
            }
        }
        ("TEXT", _) => SpecificFields::Text {
            subtype: istring(subtype),
            number_of_lines: lines,
        },
        _ => SpecificFields::Basic {
            r#type: istring(main_type),
            subtype: istring(subtype),
        },
    }
}

fn text_body(
    parameter_list: Vec<(IString<'static>, IString<'static>)>,
    size: u32,
    lines: u32,
) -> Body<'static> {
    Body {
        basic: BasicFields {
            parameter_list,
            id: NString(None),
            description: NString(None),
            content_transfer_encoding: istring("7bit"),
            size,
        },
        specific: SpecificFields::Text {
            subtype: istring("PLAIN"),
            number_of_lines: lines,
        },
    }
}

fn single(
    body: Body<'static>,
    extensible: bool,
    part: Option<&MessagePart<'_>>,
) -> BodyStructure<'static> {
    BodyStructure::Single {
        body,
        extension_data: extensible.then(|| SinglePartExtensionData {
            md5: NString(None),
            tail: part.map(disposition),
        }),
    }
}

fn disposition(part: &MessagePart<'_>) -> Disposition<'static> {
    Disposition {
        disposition: part.content_disposition().as_ref().map(|disposition| {
            (
                istring(&disposition.ctype().to_ascii_lowercase()),
                parameters(Some(disposition)),
            )
        }),
        tail: None,
    }
}

fn parameters(content_type: Option<&ContentType<'_>>) -> Vec<(IString<'static>, IString<'static>)> {
    content_type.map_or_else(Vec::new, |content_type| {
        content_type
            .attributes()
            .map(|(name, value)| (istring(&name.to_ascii_lowercase()), istring(value)))
            .collect()
    })
}

fn addresses(list: Option<AddressList<'_>>) -> Vec<Address<'static>> {
    let Some(list) = list else {
        return Vec::new();
    };
    let mut addresses = Vec::new();
    for item in list.iter() {
        match item {
            mail_parser::Address::Mailbox(mailbox) => {
                addresses.push(address(mailbox.name(), mailbox.address()));
            }
            mail_parser::Address::Group(group) => {
                // A group starts with its name in the mailbox field and ends with NIL there.
                addresses.push(Address {
                    name: NString(None),
                    adl: NString(None),
                    mailbox: nstring(group.name().map(|name| encode_word(name).into_bytes())),
                    host: NString(None),
                });
                for mailbox in group.mailboxes() {
                    addresses.push(address(mailbox.name(), mailbox.address()));
                }
                addresses.push(Address {
                    name: NString(None),
                    adl: NString(None),
                    mailbox: NString(None),
                    host: NString(None),
                });
            }
        }
    }
    addresses
}

fn address(name: Option<&str>, address: Option<&str>) -> Address<'static> {
    let (local, domain) = match address.and_then(|address| address.rsplit_once('@')) {
        Some((local, domain)) => (Some(local), Some(domain)),
        None => (address, None),
    };
    Address {
        name: nstring(name.map(|name| encode_word(name).into_bytes())),
        adl: NString(None),
        mailbox: nstring(local.map(|local| local.as_bytes().to_vec())),
        host: nstring(domain.map(|domain| domain.as_bytes().to_vec())),
    }
}

/// Encodes a decoded display name as an RFC 2047 word when it is not ASCII.
fn encode_word(text: &str) -> String {
    const HEX: &[u8; 16] = b"0123456789ABCDEF";
    if text.is_ascii() {
        return text.to_owned();
    }
    let mut encoded = String::from("=?utf-8?q?");
    for byte in text.bytes() {
        if byte.is_ascii_alphanumeric() {
            encoded.push(char::from(byte));
        } else if byte == b' ' {
            encoded.push('_');
        } else {
            encoded.push('=');
            encoded.push(char::from(HEX[usize::from(byte >> 4)]));
            encoded.push(char::from(HEX[usize::from(byte & 0xf)]));
        }
    }
    encoded.push_str("?=");
    encoded
}

/// Removes folding line breaks and surrounding white space from a raw header value.
fn unfold(value: &[u8]) -> Vec<u8> {
    value
        .iter()
        .copied()
        .filter(|&byte| byte != b'\r' && byte != b'\n')
        .collect::<Vec<u8>>()
        .trim_ascii()
        .to_vec()
}

fn istring(text: &str) -> IString<'static> {
    istring_bytes(text.as_bytes().to_vec())
}

fn istring_bytes(mut bytes: Vec<u8>) -> IString<'static> {
    if let Ok(text) = String::from_utf8(bytes.clone())
        && let Ok(quoted) = Quoted::try_from(text)
    {
        return IString::Quoted(quoted);
    }
    // A literal can carry anything but NUL.
    bytes.retain(|&byte| byte != 0);
    IString::Literal(Literal::unvalidated(bytes))
}

fn nstring(bytes: Option<Vec<u8>>) -> NString<'static> {
    NString(bytes.map(istring_bytes))
}
