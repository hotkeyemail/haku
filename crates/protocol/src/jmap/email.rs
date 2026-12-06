//! Email objects and their body parts, read from a stored message (RFC 8621 section 4).

use mail_parser::{Address, AddressList, MessageParser, MessagePart, PartId, PartKind};
use serde::Deserialize;
use serde_json::{Map, Value, json};
use unicode_normalization::UnicodeNormalization;

use super::{query::utc_date, request::MethodError};

/// The Email properties returned when the client names none (RFC 8621 section 4.2).
pub const DEFAULT_PROPERTIES: [&str; 24] = [
    "id",
    "blobId",
    "threadId",
    "mailboxIds",
    "keywords",
    "size",
    "receivedAt",
    "messageId",
    "inReplyTo",
    "references",
    "sender",
    "from",
    "to",
    "cc",
    "bcc",
    "replyTo",
    "subject",
    "sentAt",
    "hasAttachment",
    "preview",
    "bodyValues",
    "textBody",
    "htmlBody",
    "attachments",
];

/// The Email properties Haku returns: the defaults, `bodyStructure` and `headers`.
const SUPPORTED_PROPERTIES: [&str; 26] = [
    "id",
    "blobId",
    "threadId",
    "mailboxIds",
    "keywords",
    "size",
    "receivedAt",
    "messageId",
    "inReplyTo",
    "references",
    "sender",
    "from",
    "to",
    "cc",
    "bcc",
    "replyTo",
    "subject",
    "sentAt",
    "hasAttachment",
    "preview",
    "bodyValues",
    "textBody",
    "htmlBody",
    "attachments",
    "bodyStructure",
    "headers",
];

/// The properties read from the instance database rather than the message.
const METADATA_PROPERTIES: [&str; 7] = [
    "id",
    "blobId",
    "threadId",
    "mailboxIds",
    "keywords",
    "size",
    "receivedAt",
];

/// The body part properties returned when the client names none (RFC 8621 section 4.2).
pub const DEFAULT_BODY_PROPERTIES: [&str; 10] = [
    "partId",
    "blobId",
    "size",
    "name",
    "type",
    "charset",
    "disposition",
    "cid",
    "language",
    "location",
];

/// The body part properties Haku returns: the defaults, `subParts` and `headers`.
const SUPPORTED_BODY_PROPERTIES: [&str; 12] = [
    "partId",
    "blobId",
    "size",
    "name",
    "type",
    "charset",
    "disposition",
    "cid",
    "language",
    "location",
    "subParts",
    "headers",
];

/// Characters of body text in `preview`, the most RFC 8621 section 4.1.4 allows.
const PREVIEW_LENGTH: usize = 256;

/// Separates a message's blob ID from a part number in a part's blob ID.
///
/// A message object key is lowercase hex, so it never contains the separator.
const PART_SEPARATOR: char = '_';

/// The arguments of `Email/get` (RFC 8621 section 4.2).
#[derive(Clone, Debug, Deserialize, Eq, PartialEq)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct EmailGetArguments {
    /// The account the client reads.
    pub account_id: String,
    /// The Emails to return; RFC 8621 lets the server refuse to list all.
    #[serde(default)]
    pub ids: Option<Vec<String>>,
    /// The Email properties to return.
    #[serde(default)]
    pub properties: Option<Vec<String>>,
    /// The body part properties to return.
    #[serde(default)]
    pub body_properties: Option<Vec<String>>,
    /// Whether to return the values of the `textBody` parts.
    #[serde(default)]
    pub fetch_text_body_values: bool,
    /// Whether to return the values of the `htmlBody` parts.
    #[serde(default, rename = "fetchHTMLBodyValues")]
    pub fetch_html_body_values: bool,
    /// Whether to return the values of every text part.
    #[serde(default)]
    pub fetch_all_body_values: bool,
    /// The most octets of each body value, or zero for no limit.
    #[serde(default)]
    pub max_body_value_bytes: u64,
}

/// What `Email/get` returns for one Email, checked against what Haku supports.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct EmailProjection {
    properties: Vec<String>,
    body_properties: Vec<String>,
    fetch_text: bool,
    fetch_html: bool,
    max_body_value_bytes: usize,
}

impl EmailGetArguments {
    /// The properties to return, checked against those Haku supports.
    ///
    /// # Errors
    ///
    /// Returns `invalidArguments` naming a property Haku does not support.
    pub fn projection(&self) -> Result<EmailProjection, MethodError> {
        let mut properties = choose(
            self.properties.as_deref(),
            &DEFAULT_PROPERTIES,
            &SUPPORTED_PROPERTIES,
        )?;
        if !properties.iter().any(|property| property == "id") {
            properties.insert(0, "id".into());
        }
        let body_properties = choose(
            self.body_properties.as_deref(),
            &DEFAULT_BODY_PROPERTIES,
            &SUPPORTED_BODY_PROPERTIES,
        )?;
        Ok(EmailProjection {
            properties,
            body_properties,
            fetch_text: self.fetch_text_body_values || self.fetch_all_body_values,
            fetch_html: self.fetch_html_body_values || self.fetch_all_body_values,
            max_body_value_bytes: usize::try_from(self.max_body_value_bytes).unwrap_or(usize::MAX),
        })
    }
}

fn choose(
    requested: Option<&[String]>,
    defaults: &[&str],
    supported: &[&str],
) -> Result<Vec<String>, MethodError> {
    let Some(requested) = requested else {
        return Ok(defaults
            .iter()
            .map(|property| (*property).to_owned())
            .collect());
    };
    if let Some(unknown) = requested
        .iter()
        .find(|property| !supported.contains(&property.as_str()) && header_spec(property).is_none())
    {
        return Err(MethodError::invalid_arguments(format!(
            "the property {unknown} is not supported"
        )));
    }
    Ok(requested.to_vec())
}

/// The metadata of one Email, read from the instance database.
#[derive(Clone, Copy, Debug)]
pub struct EmailRecord<'a> {
    /// The Email's ID.
    pub id: &'a str,
    /// The blob ID of the whole message.
    pub blob_id: &'a str,
    /// The Thread's ID.
    pub thread_id: &'a str,
    /// The Mailboxes holding the Email.
    pub mailbox_ids: &'a [String],
    /// The keywords set on the Email.
    pub keywords: &'a [String],
    /// Size of the message in octets.
    pub size: u64,
    /// When the message was received, in seconds since the Unix epoch.
    pub received_at: i64,
}

impl EmailProjection {
    /// Whether the message's bytes are needed, rather than only its metadata.
    #[must_use]
    pub fn needs_message(&self) -> bool {
        self.properties
            .iter()
            .any(|property| !METADATA_PROPERTIES.contains(&property.as_str()))
    }

    /// The Email object, with the properties read from `message` when given.
    ///
    /// A message that cannot be parsed gives `null` for those properties.
    #[must_use]
    pub fn email(&self, record: &EmailRecord<'_>, message: Option<&[u8]>) -> Map<String, Value> {
        let parsed = message.and_then(|bytes| MessageParser::new().parse(bytes));
        let mut email = Map::new();
        for property in &self.properties {
            let value = match metadata(record, property) {
                Some(value) => value,
                None => parsed
                    .as_ref()
                    .map_or(Value::Null, |parsed| self.parsed(record, parsed, property)),
            };
            email.insert(property.clone(), value);
        }
        email
    }

    fn parsed(
        &self,
        record: &EmailRecord<'_>,
        message: &mail_parser::Message<'_>,
        property: &str,
    ) -> Value {
        let blob = record.blob_id;
        let parts = |parts: &mut dyn Iterator<Item = MessagePart<'_>>| -> Value {
            parts
                .map(|part| self.body_part(blob, part, false))
                .collect()
        };
        match property {
            "messageId" => message.message_id().map_or(Value::Null, |id| json!([id])),
            "inReplyTo" => text_list(message.in_reply_to()),
            "references" => text_list(message.references()),
            "sender" => addresses(message.sender()),
            "from" => addresses(message.from()),
            "to" => addresses(message.to()),
            "cc" => addresses(message.cc()),
            "bcc" => addresses(message.bcc()),
            "replyTo" => addresses(message.reply_to()),
            "subject" => message.subject().map_or(Value::Null, Value::from),
            "sentAt" => message
                .date()
                .filter(mail_parser::DateTime::is_valid)
                .map_or(Value::Null, |date| date.to_rfc3339().into()),
            "hasAttachment" => message.has_attachments().into(),
            // RFC 8621 section 4.1.4: whitespace is collapsed in the preview.
            "preview" => message
                .body_preview(PREVIEW_LENGTH)
                .map_or_else(String::new, |preview| {
                    preview.split_whitespace().collect::<Vec<_>>().join(" ")
                })
                .into(),
            "textBody" => parts(&mut message.text_body()),
            "htmlBody" => parts(&mut message.html_body()),
            "attachments" => parts(&mut message.attachments()),
            "bodyStructure" => self.body_part(blob, message.root_part(), true),
            "bodyValues" => self.body_values(message).into(),
            "headers" => headers_json(message.headers()),
            _ => header_value(message.headers(), property),
        }
    }

    fn body_part(&self, blob: &str, part: MessagePart<'_>, with_children: bool) -> Value {
        let multipart = part.is_multipart();
        let mut object = Map::new();
        for property in &self.body_properties {
            let value = match property.as_str() {
                "partId" if !multipart => part.id().to_string().into(),
                "blobId" if !multipart => part_blob_id(blob, part.id()).into(),
                "size" if !multipart => part.decoded_len().into(),
                "size" => 0.into(),
                "name" => part.attachment_name().map_or(Value::Null, Value::from),
                "type" => media_type(&part).into(),
                "charset" => charset(&part),
                "disposition" => part
                    .content_disposition()
                    .map_or(Value::Null, |disposition| {
                        disposition.ctype().to_ascii_lowercase().into()
                    }),
                "cid" => part.content_id().map_or(Value::Null, Value::from),
                "language" => text_list(part.content_language()),
                "location" => part.content_location().map_or(Value::Null, Value::from),
                "subParts" if multipart && with_children => part
                    .children()
                    .map(|child| self.body_part(blob, child, true))
                    .collect(),
                "headers" => headers_json(part.headers()),
                _ => header_value(part.headers(), property),
            };
            object.insert(property.clone(), value);
        }
        Value::Object(object)
    }

    fn body_values(&self, message: &mail_parser::Message<'_>) -> Map<String, Value> {
        let mut values = Map::new();
        let text = message.text_body().filter(|_| self.fetch_text);
        let html = message.html_body().filter(|_| self.fetch_html);
        for part in text.chain(html) {
            let Some((text, problems)) = part.text_checked() else {
                continue;
            };
            let limit = if self.max_body_value_bytes == 0 {
                text.len()
            } else {
                text.floor_char_boundary(self.max_body_value_bytes)
            };
            values.insert(
                part.id().to_string(),
                json!({
                    "value": &text[..limit],
                    "isEncodingProblem": !problems.is_empty(),
                    "isTruncated": limit < text.len(),
                }),
            );
        }
        values
    }
}

fn metadata(record: &EmailRecord<'_>, property: &str) -> Option<Value> {
    Some(match property {
        "id" => record.id.into(),
        "blobId" => record.blob_id.into(),
        "threadId" => record.thread_id.into(),
        "mailboxIds" => Value::Object(
            record
                .mailbox_ids
                .iter()
                .map(|id| (id.clone(), Value::Bool(true)))
                .collect(),
        ),
        "keywords" => Value::Object(
            record
                .keywords
                .iter()
                .map(|keyword| (keyword.clone(), Value::Bool(true)))
                .collect(),
        ),
        "size" => record.size.into(),
        "receivedAt" => utc_date(record.received_at).into(),
        _ => return None,
    })
}

fn text_list(list: Option<mail_parser::TextList<'_>>) -> Value {
    list.map_or(Value::Null, |list| list.iter().collect())
}

/// An address list in its `asAddresses` form, with group members flattened.
fn addresses(list: Option<AddressList<'_>>) -> Value {
    let Some(list) = list else {
        return Value::Null;
    };
    let mut flattened = Vec::new();
    for address in list.iter() {
        match address {
            Address::Mailbox(mailbox) => flattened.push(mailbox),
            Address::Group(group) => flattened.extend(group.mailboxes()),
        }
    }
    flattened
        .into_iter()
        .map(|mailbox| json!({"name": mailbox.name(), "email": mailbox.address()}))
        .collect()
}

fn media_type(part: &MessagePart<'_>) -> String {
    match part.content_type() {
        Some(content_type) => match content_type.subtype() {
            Some(subtype) => format!("{}/{subtype}", content_type.ctype()),
            None => content_type.ctype().to_owned(),
        }
        .to_ascii_lowercase(),
        // RFC 2045 section 5.2: a part without Content-Type is text/plain,
        // or message/rfc822 inside multipart/digest.
        None if matches!(part.kind(), PartKind::Message(_)) => "message/rfc822".into(),
        None => "text/plain".into(),
    }
}

fn charset(part: &MessagePart<'_>) -> Value {
    let declared = part
        .content_type()
        .and_then(|content_type| content_type.attribute("charset"));
    match (declared, part.is_text()) {
        (Some(charset), _) => charset.into(),
        // RFC 2046 section 4.1.2: text without a charset is US-ASCII.
        (None, true) => "us-ascii".into(),
        (None, false) => Value::Null,
    }
}

/// The blob ID of one part of a message.
#[must_use]
pub fn part_blob_id(message_blob_id: &str, part: PartId) -> String {
    format!("{message_blob_id}{PART_SEPARATOR}{part}")
}

/// Splits a blob ID into the message's blob ID and, for a part, its number.
#[must_use]
pub fn split_blob_id(blob_id: &str) -> (&str, Option<PartId>) {
    if let Some((message, part)) = blob_id.split_once(PART_SEPARATOR)
        && let Ok(number) = part.parse::<PartId>()
        && number.to_string() == part
    {
        return (message, Some(number));
    }
    (blob_id, None)
}

/// The decoded content of one part of a message, as its blob holds it.
///
/// Returns `None` if the message cannot be parsed, has no such part, or the
/// part is a multipart, which has no blob of its own.
#[must_use]
pub fn part_content(message: &[u8], part: PartId) -> Option<Vec<u8>> {
    let parsed = MessageParser::new().parse(message)?;
    let part = parsed.part(part)?;
    (!part.is_multipart()).then(|| part.decoded().into_owned())
}

/// Parses the JMAP header property grammar, including the optional `:all`.
#[derive(Clone, Copy)]
enum HeaderFieldForm {
    Raw,
    Text,
    Addresses,
    GroupedAddresses,
    MessageIds,
    Date,
    URLs,
}

/// Checks whether a value is a nonempty header field name (RFC 5322 section 3.6.8).
#[must_use]
pub fn is_valid_header_name(name: &str) -> bool {
    /// Inclusive ranges of printable ASCII field-name bytes around the colon delimiter.
    const FTEXT: [std::ops::RangeInclusive<u8>; 2] = [b'!'..=b'9', b';'..=b'~'];
    !name.is_empty()
        && name
            .bytes()
            .all(|byte| FTEXT.iter().any(|range| range.contains(&byte)))
}

fn header_spec(property: &str) -> Option<(&str, HeaderFieldForm, bool)> {
    use HeaderFieldForm as HeaderForm;
    let mut parts = property.strip_prefix("header:")?.split(':');
    let name = parts.next()?;
    if !is_valid_header_name(name) {
        return None;
    }
    let next = parts.next();
    let (form, all) = match next {
        None => (HeaderForm::Raw, false),
        Some("all") => (HeaderForm::Raw, true),
        Some(form) => {
            let form = match form {
                "asRaw" => HeaderForm::Raw,
                "asText" => HeaderForm::Text,
                "asAddresses" => HeaderForm::Addresses,
                "asGroupedAddresses" => HeaderForm::GroupedAddresses,
                "asMessageIds" => HeaderForm::MessageIds,
                "asDate" => HeaderForm::Date,
                "asURLs" => HeaderForm::URLs,
                _ => return None,
            };
            (
                form,
                match parts.next() {
                    None => false,
                    Some("all") => true,
                    _ => return None,
                },
            )
        }
    };
    if parts.next().is_some() || !header_form_allowed(name, form) {
        return None;
    }
    Some((name, form, all))
}

/// RFC 8621 section 4.1.2 restricts parsed forms for fields defined by
/// RFC 5322 and RFC 2369; extension fields may use any form.
fn header_form_allowed(name: &str, form: HeaderFieldForm) -> bool {
    use HeaderFieldForm as Form;
    if matches!(form, Form::Raw) {
        return true;
    }
    let name = name.to_ascii_lowercase();
    match name.as_str() {
        "subject" | "comments" | "keywords" => matches!(form, Form::Text),
        "from" | "sender" | "reply-to" | "to" | "cc" | "bcc" | "resent-from" | "resent-sender"
        | "resent-reply-to" | "resent-to" | "resent-cc" | "resent-bcc" => {
            matches!(form, Form::Addresses | Form::GroupedAddresses)
        }
        "message-id" | "in-reply-to" | "references" | "resent-message-id" => {
            matches!(form, Form::MessageIds)
        }
        "date" | "resent-date" => matches!(form, Form::Date),
        "list-help" | "list-unsubscribe" | "list-subscribe" | "list-post" | "list-owner"
        | "list-archive" => matches!(form, Form::URLs),
        "return-path" | "received" => false,
        _ => true,
    }
}

/// The field value keeps its folds and leading whitespace but not its final
/// line ending or NUL octets (RFC 8621 section 4.1.2.1).
fn raw_header_value(bytes: &[u8]) -> String {
    let bytes = bytes
        .strip_suffix(b"\r\n")
        .or_else(|| bytes.strip_suffix(b"\n"))
        .unwrap_or(bytes);
    String::from_utf8_lossy(bytes)
        .chars()
        .filter(|ch| *ch != '\0')
        .collect()
}

fn header_value(headers: mail_parser::Headers<'_>, property: &str) -> Value {
    use HeaderFieldForm as HeaderForm;
    let Some((name, form, all)) = header_spec(property) else {
        return Value::Null;
    };
    let values: Vec<Value> = headers.iter().filter(|header| header.name().as_str().eq_ignore_ascii_case(name)).map(|header| {
        let parser_form = match form {
            HeaderForm::Raw | HeaderForm::URLs => mail_parser::HeaderForm::Raw,
            HeaderForm::Text => mail_parser::HeaderForm::Text,
            HeaderForm::Addresses | HeaderForm::GroupedAddresses => mail_parser::HeaderForm::Addresses,
            HeaderForm::MessageIds => mail_parser::HeaderForm::MessageIds,
            HeaderForm::Date => mail_parser::HeaderForm::Date,
        };
        let parsed = header.parse_as(parser_form);
        let value = parsed.value();
        match form {
            HeaderForm::Raw => raw_header_value(header.raw_value()).into(),
            HeaderForm::Text => value.as_text().map_or(Value::Null, |text| text.nfc().collect::<String>().into()),
            HeaderForm::Addresses => addresses(value.as_address()),
            HeaderForm::GroupedAddresses => value.as_address().map_or(Value::Null, |list| {
                list.groups().map(|(name, mailboxes)| json!({
                    "name": name,
                    "addresses": mailboxes.map(|mailbox| json!({"name": mailbox.name(), "email": mailbox.address()})).collect::<Vec<_>>()
                })).collect()
            }),
            HeaderForm::MessageIds => value.as_text_list().map_or_else(|| value.as_text().map_or(Value::Null, |id| json!([id])), |list| list.iter().collect()),
            HeaderForm::URLs => {
                let raw = String::from_utf8_lossy(header.raw_value());
                let urls: Vec<_> = raw.split('<').skip(1).filter_map(|part| part.split_once('>').map(|(url, _)| url.to_owned())).collect();
                if urls.is_empty() { Value::Null } else { json!(urls) }
            },
            HeaderForm::Date => value.as_datetime().filter(mail_parser::DateTime::is_valid)
                .map_or(Value::Null, |date| utc_date(date.to_timestamp()).into()),
        }
    }).collect();
    if all {
        Value::Array(values)
    } else {
        values.into_iter().last().unwrap_or(Value::Null)
    }
}

fn headers_json(headers: mail_parser::Headers<'_>) -> Value {
    headers
        .iter()
        .map(|header| {
            let value = raw_header_value(header.raw_value());
            json!({
                "name": header.name().as_str(),
                "value": value,
            })
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use serde_json::{Value, json};

    use super::{EmailGetArguments, EmailRecord, part_blob_id, part_content, split_blob_id};

    const MESSAGE: &[u8] = b"From: Ada <ada@example.test>\r\n\
To: team: bob@example.test, carol@example.test;\r\n\
Subject: Plans\r\n\
Message-ID: <2@example.test>\r\n\
In-Reply-To: <1@example.test>\r\n\
Date: Tue, 14 Nov 2023 23:13:20 +0100\r\n\
MIME-Version: 1.0\r\n\
Content-Type: multipart/mixed; boundary=b\r\n\
\r\n\
--b\r\n\
Content-Type: text/plain; charset=utf-8\r\n\
\r\n\
Caf\xc3\xa9 at noon\r\n\
--b\r\n\
Content-Type: application/octet-stream; name=notes.bin\r\n\
Content-Disposition: attachment; filename=notes.bin\r\n\
Content-Transfer-Encoding: base64\r\n\
\r\n\
AAEC\r\n\
--b--\r\n";

    fn get(arguments: Value) -> Result<EmailGetArguments, serde_json::Error> {
        serde_json::from_value(arguments)
    }

    fn record() -> EmailRecord<'static> {
        EmailRecord {
            id: "e1",
            blob_id: "k",
            thread_id: "t1",
            mailbox_ids: &[],
            keywords: &[],
            size: 10,
            received_at: 1_700_000_000,
        }
    }

    #[test]
    fn email_reads_headers_from_the_message() -> Result<(), Box<dyn std::error::Error>> {
        let projection =
            get(json!({"accountId": "a", "fetchTextBodyValues": true}))?.projection()?;
        let email = Value::Object(projection.email(&record(), Some(MESSAGE)));
        assert_eq!(email["subject"], "Plans");
        assert_eq!(email["messageId"], json!(["2@example.test"]));
        assert_eq!(email["inReplyTo"], json!(["1@example.test"]));
        assert_eq!(
            email["from"],
            json!([{"name": "Ada", "email": "ada@example.test"}])
        );
        assert_eq!(email["to"].as_array().map(Vec::len), Some(2));
        assert_eq!(email["sentAt"], "2023-11-14T23:13:20+01:00");
        assert_eq!(email["receivedAt"], "2023-11-14T22:13:20Z");
        assert_eq!(email["hasAttachment"], true);
        assert_eq!(email["preview"], "Café at noon");
        Ok(())
    }

    #[test]
    fn header_properties_parse_forms_and_repeated_fields() -> Result<(), Box<dyn std::error::Error>>
    {
        let message = b"X-Note: first\r\nX-Note: second\r\nFrom: Ada <ada@example.test>\r\nDate: Tue, 14 Nov 2023 23:13:20 +0100\r\n\r\nHello";
        let projection = get(json!({"accountId": "a", "properties": [
            "header:X-Note:asText", "header:x-note:asText:all", "header:Absent:all",
            "header:From:asAddresses", "header:Date:asDate"
        ]}))?
        .projection()?;
        let email = projection.email(&record(), Some(message));
        assert_eq!(email["header:X-Note:asText"], "second");
        assert_eq!(
            email["header:x-note:asText:all"],
            json!(["first", "second"])
        );
        assert_eq!(email["header:Absent:all"], json!([]));
        assert_eq!(
            email["header:From:asAddresses"],
            json!([{"name": "Ada", "email": "ada@example.test"}])
        );
        assert!(email["header:Date:asDate"].is_string());
        Ok(())
    }

    #[test]
    fn header_forms_follow_the_standard_field_restrictions()
    -> Result<(), Box<dyn std::error::Error>> {
        for property in [
            "header:FrOm:asDate",
            "header:subject:asAddresses",
            "header:LIST-POST:asText",
            "header:Received:asMessageIds",
            "header:Date:asURLs",
        ] {
            assert!(
                get(json!({"accountId": "a", "properties": [property]}))?
                    .projection()
                    .is_err(),
                "{property}"
            );
            assert!(
                get(json!({"accountId": "a", "bodyProperties": [property]}))?
                    .projection()
                    .is_err(),
                "{property}"
            );
        }
        for property in [
            "header:fRoM:asGroupedAddresses",
            "header:subject:asText",
            "header:list-post:asURLs",
            "header:date:asDate",
            "header:message-id:asMessageIds",
            "header:received:asRaw",
            "header:X-Custom:asDate",
            "header:List-Id:asText",
        ] {
            assert!(
                get(json!({"accountId": "a", "properties": [property]}))?
                    .projection()
                    .is_ok(),
                "{property}"
            );
        }
        Ok(())
    }

    #[test]
    fn raw_headers_keep_folding_and_remove_nul_and_text_is_nfc()
    -> Result<(), Box<dyn std::error::Error>> {
        let message = b"X-Note:  first\0\r\n\tsecond\r\nSubject: Cafe\xcc\x81\r\n\r\nBody";
        let projection = get(json!({"accountId": "a", "properties": ["headers", "header:X-Note:asRaw", "header:Subject:asText"]}))?.projection()?;
        let email = projection.email(&record(), Some(message));
        assert_eq!(email["header:X-Note:asRaw"], "  first\r\n\tsecond");
        assert_eq!(email["headers"][0]["value"], "  first\r\n\tsecond");
        assert_eq!(email["header:Subject:asText"], "Café");
        Ok(())
    }

    #[test]
    fn email_lists_body_parts_with_their_blobs() -> Result<(), Box<dyn std::error::Error>> {
        let projection =
            get(json!({"accountId": "a", "fetchTextBodyValues": true}))?.projection()?;
        let email = Value::Object(projection.email(&record(), Some(MESSAGE)));
        let text_part = &email["textBody"][0];
        assert_eq!(text_part["type"], "text/plain");
        assert_eq!(text_part["charset"], "utf-8");
        let part_id = text_part["partId"].as_str().ok_or("partId is a string")?;
        assert_eq!(email["bodyValues"][part_id]["value"], "Café at noon");
        let attachment = &email["attachments"][0];
        assert_eq!(attachment["name"], "notes.bin");
        assert_eq!(attachment["disposition"], "attachment");
        assert_eq!(attachment["size"], 3);
        let blob = attachment["blobId"].as_str().ok_or("blobId is a string")?;
        let (message_blob, part) = split_blob_id(blob);
        assert_eq!(message_blob, "k");
        let part = part.ok_or("the attachment has a part number")?;
        assert_eq!(part_content(MESSAGE, part), Some(vec![0, 1, 2]));
        Ok(())
    }

    #[test]
    fn body_values_are_truncated_on_a_character_boundary() -> Result<(), Box<dyn std::error::Error>>
    {
        let projection = get(json!({
            "accountId": "a", "properties": ["bodyValues"],
            "fetchAllBodyValues": true, "maxBodyValueBytes": 4
        }))?
        .projection()?;
        let email = projection.email(&record(), Some(MESSAGE));
        let value = email["bodyValues"]
            .as_object()
            .and_then(|values| values.values().next())
            .ok_or("one body value")?;
        assert_eq!(value["value"], "Caf");
        assert_eq!(value["isTruncated"], true);
        Ok(())
    }

    #[test]
    fn projection_rejects_unsupported_properties_and_keeps_id()
    -> Result<(), Box<dyn std::error::Error>> {
        assert!(
            get(json!({"accountId": "a", "properties": ["header:X-Spam:invalid"]}))?
                .projection()
                .is_err()
        );
        let projection = get(json!({"accountId": "a", "properties": ["size"]}))?.projection()?;
        assert!(!projection.needs_message());
        let email = projection.email(&record(), None);
        assert_eq!(email.keys().collect::<Vec<_>>(), ["id", "size"]);
        Ok(())
    }

    #[test]
    fn blob_ids_of_parts_round_trip_and_reject_padding() {
        assert_eq!(split_blob_id(&part_blob_id("k", 7)), ("k", Some(7)));
        assert_eq!(split_blob_id("k"), ("k", None));
        assert_eq!(split_blob_id("k_07"), ("k_07", None));
    }

    #[test]
    fn email_includes_stored_keywords() -> Result<(), Box<dyn std::error::Error>> {
        let keywords = ["$seen".to_owned(), "$flagged".to_owned()];
        let record = EmailRecord {
            keywords: &keywords,
            ..record()
        };
        let projection =
            get(json!({"accountId": "a", "properties": ["keywords"]}))?.projection()?;
        let email = projection.email(&record, None);
        assert_eq!(email["keywords"], json!({"$seen": true, "$flagged": true}));
        Ok(())
    }

    #[test]
    fn email_and_body_parts_return_raw_headers() -> Result<(), Box<dyn std::error::Error>> {
        let projection = get(json!({
            "accountId": "a",
            "properties": ["headers", "textBody"],
            "bodyProperties": ["partId", "headers"],
        }))?
        .projection()?;
        let email = Value::Object(projection.email(&record(), Some(MESSAGE)));
        let headers = email["headers"].as_array().ok_or("headers array")?;
        assert!(headers.iter().any(|header| {
            header["name"] == "From"
                && header["value"]
                    .as_str()
                    .is_some_and(|value| value.contains("ada@example.test"))
        }));
        let part_headers = email["textBody"][0]["headers"]
            .as_array()
            .ok_or("part headers array")?;
        assert!(
            part_headers
                .iter()
                .any(|header| header["name"] == "Content-Type")
        );
        Ok(())
    }
}
