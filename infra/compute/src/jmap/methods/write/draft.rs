//! Compose draft MIME from JMAP Email creation properties.

use haku_core::{email_address::EmailAddress, message::MessageId};
use haku_protocol::{
    jmap::{
        email::{part_content, split_blob_id},
        query::parse_utc_date,
        set::SetError,
    },
    submission::ensure_final_crlf,
};
use haku_storage::MessageObjectKey;
use mail_builder::{
    MessageBuilder,
    encoders::base64::base64_encode_mime,
    headers::{address::Address, content_type::ContentType},
    mime::MimePart,
};
use serde::Deserialize;
use serde_json::{Value, json};

use super::{ImportPrepError, Reader, server_fail_caused_by};

/// Bound the recursion independently of the size limit on a JMAP request.
const MAX_MIME_DEPTH: usize = 32;

/// RFC 5322 section 2.1.1: the longest line, without its CRLF.
const MAX_LINE_OCTETS: usize = 998;

/// Leaves room for a header name and angle brackets on the same line as a message or content ID.
const MAX_ID_OCTETS: usize = MAX_LINE_OCTETS - 32;

#[derive(Default, Deserialize)]
#[serde(default, rename_all = "camelCase", deny_unknown_fields)]
pub(super) struct Draft {
    pub(super) mailbox_ids: Value,
    pub(super) keywords: Value,
    received_at: Option<String>,
    from: Option<Vec<Mailbox>>,
    sender: Option<Vec<Mailbox>>,
    to: Option<Vec<Mailbox>>,
    cc: Option<Vec<Mailbox>>,
    bcc: Option<Vec<Mailbox>>,
    reply_to: Option<Vec<Mailbox>>,
    subject: Option<String>,
    message_id: Option<Vec<String>>,
    in_reply_to: Option<Vec<String>>,
    references: Option<Vec<String>>,
    sent_at: Option<String>,
    body_structure: Option<Part>,
    text_body: Option<Vec<Part>>,
    html_body: Option<Vec<Part>>,
    attachments: Option<Vec<Part>>,
    body_values: Option<std::collections::BTreeMap<String, BodyValue>>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Mailbox {
    name: Option<String>,
    email: EmailAddress,
}

#[derive(Default, Deserialize)]
#[serde(default, rename_all = "camelCase", deny_unknown_fields)]
struct Part {
    #[serde(rename = "partId")]
    value_id: Option<String>,
    blob_id: Option<String>,
    #[serde(rename = "type")]
    media_type: Option<String>,
    name: Option<String>,
    charset: Option<String>,
    disposition: Option<String>,
    cid: Option<String>,
    language: Option<Vec<String>>,
    location: Option<String>,
    size: Option<u64>,
    sub_parts: Option<Vec<Self>>,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct BodyValue {
    value: String,
    #[serde(default)]
    is_encoding_problem: bool,
    #[serde(default)]
    is_truncated: bool,
}

struct DraftBlobs<'a, 'stores> {
    reader: &'a Reader<'stores>,
    now: i64,
    remaining_bytes: usize,
}

impl Draft {
    pub(super) fn received_at(&self, now: i64) -> Result<i64, ImportPrepError> {
        self.received_at
            .as_deref()
            .map(parse_utc_date)
            .transpose()
            .map(|date| date.unwrap_or(now))
            .map_err(|_invalid| invalid("receivedAt", "receivedAt must be a UTCDate"))
    }

    pub(super) async fn compose(
        &self,
        reader: &Reader<'_>,
        id: MessageId,
        now: i64,
    ) -> Result<Vec<u8>, ImportPrepError> {
        let mut builder = self.headers(id, now)?;
        let mut body = DraftBlobs {
            reader,
            now,
            remaining_bytes: usize::try_from(reader.limits.max_size_upload).unwrap_or(usize::MAX),
        };
        if let Some(part) = &self.body_structure {
            if self.text_body.is_some() || self.html_body.is_some() || self.attachments.is_some() {
                return Err(invalid(
                    "bodyStructure",
                    "choose a single representation of the body",
                ));
            }
            builder = builder.body(self.part(&mut body, part, None, 0).await?);
        } else {
            builder = builder.body(self.simple_body(&mut body).await?);
        }
        let mut bytes = builder.write_to_vec().map_err(|cause| {
            ImportPrepError::Method(server_fail_caused_by("cannot compose draft", cause))
        })?;
        ensure_final_crlf(&mut bytes);
        if !is_seven_bit(&bytes) {
            return Err(invalid("bodyStructure", "draft must use 7-bit MIME"));
        }
        Ok(bytes)
    }

    fn headers(&self, id: MessageId, now: i64) -> Result<MessageBuilder<'_>, ImportPrepError> {
        // RFC 8621 section 4.1.1: sentAt is a Date, so it may carry an offset.
        let sent_at = match &self.sent_at {
            Some(date) => mail_parser::DateTime::parse_rfc3339(date)
                .filter(mail_parser::DateTime::is_valid)
                .ok_or_else(|| invalid("sentAt", "sentAt must be a Date"))?
                .to_timestamp(),
            None => now,
        };
        let mut builder = MessageBuilder::new().date(sent_at);
        for (property, header, values) in [
            ("from", "From", &self.from),
            ("sender", "Sender", &self.sender),
            ("to", "To", &self.to),
            ("cc", "Cc", &self.cc),
            ("bcc", "Bcc", &self.bcc),
            ("replyTo", "Reply-To", &self.reply_to),
        ] {
            if let Some(values) = values.as_ref().filter(|values| !values.is_empty()) {
                let addresses = values
                    .iter()
                    .map(|mailbox| {
                        let name = safe_header(property, mailbox.name.as_deref())?;
                        Ok(Address::new_address(name, mailbox.email.as_str()))
                    })
                    .collect::<Result<Vec<_>, ImportPrepError>>()?;
                builder = builder.header(header, Address::new_list(addresses));
            }
        }
        if let Some(subject) = safe_header("subject", self.subject.as_deref())? {
            builder = builder.subject(subject);
        }
        for (property, header, ids) in [
            ("messageId", "Message-ID", &self.message_id),
            ("inReplyTo", "In-Reply-To", &self.in_reply_to),
            ("references", "References", &self.references),
        ] {
            if let Some(ids) = ids.as_ref().filter(|ids| !ids.is_empty()) {
                if !ids.iter().all(|id| valid_id(id)) {
                    return Err(invalid(property, "invalid Message-ID"));
                }
                builder = builder.header(
                    header,
                    mail_builder::headers::message_id::MessageId::from(
                        ids.iter().map(String::as_str).collect::<Vec<_>>(),
                    ),
                );
            } else if property == "messageId" {
                let domain = self
                    .from
                    .iter()
                    .flatten()
                    .next()
                    .map_or("haku.invalid", |mailbox| mailbox.email.domain());
                builder = builder.message_id(format!("{id}@{domain}"));
            }
        }
        Ok(builder)
    }

    async fn simple_body(
        &self,
        draft: &mut DraftBlobs<'_, '_>,
    ) -> Result<MimePart<'_>, ImportPrepError> {
        let mut alternatives = Vec::new();
        for (property, kind, parts) in [
            ("textBody", "text/plain", &self.text_body),
            ("htmlBody", "text/html", &self.html_body),
        ] {
            if let Some(parts) = parts.as_ref().filter(|parts| !parts.is_empty()) {
                let [part] = parts.as_slice() else {
                    return Err(invalid(property, "expected one body part"));
                };
                if part
                    .media_type
                    .as_deref()
                    .is_some_and(|media_type| !media_type.eq_ignore_ascii_case(kind))
                {
                    return Err(invalid(property, "unexpected body part media type"));
                }
                alternatives.push(self.leaf(draft, part, kind, None).await?);
            }
        }
        let body = match alternatives.len() {
            0 => MimePart::new("text/plain", ""),
            1 => alternatives.remove(0),
            _ => MimePart::new("multipart/alternative", alternatives),
        };
        let Some(attachments) = self.attachments.as_ref().filter(|parts| !parts.is_empty()) else {
            return Ok(body);
        };
        let mut parts = vec![body];
        for part in attachments {
            parts.push(self.part(draft, part, Some("attachment"), 0).await?);
        }
        Ok(MimePart::new("multipart/mixed", parts))
    }

    async fn part<'a>(
        &'a self,
        draft: &mut DraftBlobs<'_, '_>,
        part: &'a Part,
        default_disposition: Option<&'a str>,
        depth: usize,
    ) -> Result<MimePart<'a>, ImportPrepError> {
        let kind = part
            .media_type
            .as_deref()
            .unwrap_or("application/octet-stream");
        if depth >= MAX_MIME_DEPTH {
            return Err(invalid(
                "bodyStructure",
                "body structure is too deeply nested",
            ));
        }
        if let Some(children) = &part.sub_parts {
            if children.is_empty()
                || !is_of_type(kind, "multipart")
                || !valid_media_type(kind)
                || part.value_id.is_some()
                || part.blob_id.is_some()
            {
                return Err(invalid("bodyStructure", "invalid multipart body"));
            }
            let mut parts = Vec::with_capacity(children.len());
            for child in children {
                parts.push(Box::pin(self.part(draft, child, None, depth + 1)).await?);
            }
            return part.decorate(MimePart::new(kind, parts), default_disposition);
        }
        self.leaf(draft, part, kind, default_disposition).await
    }

    async fn leaf<'a>(
        &'a self,
        draft: &mut DraftBlobs<'_, '_>,
        part: &'a Part,
        kind: &'a str,
        default_disposition: Option<&'a str>,
    ) -> Result<MimePart<'a>, ImportPrepError> {
        if !valid_media_type(kind) || is_of_type(kind, "multipart") || part.sub_parts.is_some() {
            return Err(invalid("bodyStructure", "invalid leaf media type"));
        }
        let mime = match (&part.value_id, &part.blob_id) {
            (Some(id), None) if part.size.is_none() && is_of_type(kind, "text") => {
                // Body values are JSON strings, so UTF-8 is the only charset they can be in.
                if part
                    .charset
                    .as_deref()
                    .is_some_and(|charset| !charset.eq_ignore_ascii_case("utf-8"))
                {
                    return Err(invalid("charset", "a body value is always utf-8"));
                }
                let value = self
                    .body_values
                    .as_ref()
                    .and_then(|values| values.get(id))
                    .filter(|value| !value.is_encoding_problem && !value.is_truncated)
                    .ok_or_else(|| invalid("bodyValues", "missing or incomplete body value"))?;
                MimePart::new(kind, with_crlf_lines(&value.value))
            }
            (None, Some(blob)) => {
                let bytes = draft.read_blob(blob).await?;
                let mut content_type = ContentType::new(kind);
                if let Some(charset) = safe_header("charset", part.charset.as_deref())? {
                    content_type = content_type.attribute("charset", charset);
                }
                encoded_blob(content_type, kind, bytes)?
            }
            _ => return Err(invalid("bodyStructure", "expected a partId or blobId")),
        };
        part.decorate(mime, default_disposition)
    }
}

impl DraftBlobs<'_, '_> {
    fn charge(&mut self, size: usize) -> Result<(), ImportPrepError> {
        self.remaining_bytes = self.remaining_bytes.checked_sub(size).ok_or_else(|| {
            ImportPrepError::Draft(json!({
                "type": "tooLarge",
                "description": "draft body exceeds the account's attachment limit",
            }))
        })?;
        Ok(())
    }

    async fn read_blob(&mut self, id: &str) -> Result<Vec<u8>, ImportPrepError> {
        let bytes = self.reader.draft_blob(id, self.now).await?;
        self.charge(bytes.len())?;
        Ok(bytes)
    }
}

impl Part {
    /// Adds the part's own headers. A named part needs a disposition to carry the name.
    fn decorate<'a>(
        &'a self,
        mut part: MimePart<'a>,
        default_disposition: Option<&'a str>,
    ) -> Result<MimePart<'a>, ImportPrepError> {
        let name = safe_header("name", self.name.as_deref())?;
        let disposition = self
            .disposition
            .as_deref()
            .or(default_disposition)
            .or_else(|| name.map(|_name| "attachment"));
        if let Some(disposition) = disposition {
            if !matches!(disposition, "inline" | "attachment") {
                return Err(invalid("disposition", "unsupported disposition"));
            }
            let mut header = ContentType::new(disposition);
            if let Some(name) = name {
                header = header.attribute("filename", name);
            }
            part = part.header("Content-Disposition", header);
        }
        if let Some(cid) = safe_header("cid", self.cid.as_deref())? {
            if !valid_id(cid) {
                return Err(invalid("cid", "invalid Content-ID"));
            }
            part = part.cid(cid);
        }
        if let Some(location) = safe_header("location", self.location.as_deref())? {
            part = part.location(location);
        }
        if let Some(language) = &self.language {
            let language = language.join(", ");
            safe_header("language", Some(&language))?;
            part = part.language(language);
        }
        Ok(part)
    }
}

impl Reader<'_> {
    async fn draft_blob(&self, id: &str, now: i64) -> Result<Vec<u8>, ImportPrepError> {
        let (parent, part) = split_blob_id(id);
        let missing = || ImportPrepError::Draft(json!({"type": "blobNotFound", "notFound": [id]}));
        let key: MessageObjectKey = parent.parse().map_err(|_invalid| missing())?;
        if !self
            .databases
            .mail_account_has_blob(self.instance_id, self.mail_account_id, &key, now)
            .await
            .map_err(|cause| {
                ImportPrepError::Method(server_fail_caused_by("cannot look up draft blob", cause))
            })?
        {
            return Err(missing());
        }
        let bytes = self
            .message_storage
            .get(self.instance_id, &key)
            .await
            .map_err(|cause| {
                ImportPrepError::Method(server_fail_caused_by("cannot read draft blob", cause))
            })?;
        match part {
            Some(part) => part_content(&bytes, part).ok_or_else(missing),
            None => Ok(bytes),
        }
    }
}

fn safe_header<'a>(
    property: &str,
    value: Option<&'a str>,
) -> Result<Option<&'a str>, ImportPrepError> {
    if value.is_some_and(|text| {
        text.chars()
            .any(|character| character.is_control() && character != '\t')
    }) {
        return Err(invalid(property, "control character in header"));
    }
    Ok(value)
}

/// RFC 8621 section 4.1.4 gives body values LF line endings. MIME needs CRLF.
fn with_crlf_lines(value: &str) -> String {
    value
        .replace("\r\n", "\n")
        .replace('\r', "\n")
        .replace('\n', "\r\n")
}

/// Encodes uploaded octets so they reach the recipient unchanged.
fn encoded_blob<'a>(
    content_type: ContentType<'a>,
    kind: &str,
    bytes: Vec<u8>,
) -> Result<MimePart<'a>, ImportPrepError> {
    // RFC 2046 section 5.2.1 allows no transfer encoding that would make a message 7-bit.
    let (encoding, contents) = if kind.eq_ignore_ascii_case("message/rfc822") {
        if !is_seven_bit(&bytes) {
            return Err(invalid(
                "bodyStructure",
                "an attached message must already be 7-bit",
            ));
        }
        ("7bit", bytes)
    } else {
        let mut encoded = Vec::new();
        base64_encode_mime(&bytes, &mut encoded, false).map_err(|cause| {
            ImportPrepError::Method(server_fail_caused_by("cannot encode draft blob", cause))
        })?;
        ("base64", encoded)
    };
    Ok(MimePart::new(content_type, contents).transfer_encoding(encoding))
}

/// RFC 2045 section 2.7: lines of ASCII without NUL, each ending in CRLF.
fn is_seven_bit(bytes: &[u8]) -> bool {
    bytes.is_ascii()
        && bytes.split_inclusive(|byte| *byte == b'\n').all(|line| {
            let content = line.strip_suffix(b"\r\n").unwrap_or(line);
            content.len() <= MAX_LINE_OCTETS
                && !content
                    .iter()
                    .any(|byte| matches!(byte, b'\0' | b'\r' | b'\n'))
        })
}

/// A message or content ID without its angle brackets.
fn valid_id(id: &str) -> bool {
    !id.is_empty()
        && id.len() <= MAX_ID_OCTETS
        && id
            .bytes()
            .all(|byte| byte.is_ascii_graphic() && !matches!(byte, b'<' | b'>'))
}

/// Whether the media type has this top-level type, in any case (RFC 2045 section 5.1).
fn is_of_type(media_type: &str, top_level: &str) -> bool {
    media_type
        .split_once('/')
        .is_some_and(|(kind, _subtype)| kind.eq_ignore_ascii_case(top_level))
}

fn valid_media_type(value: &str) -> bool {
    value.split_once('/').is_some_and(|(kind, subtype)| {
        [kind, subtype].iter().all(|token| {
            !token.is_empty()
                && token
                    .bytes()
                    .all(|byte| byte.is_ascii_alphanumeric() || b"!#$&^_.+-".contains(&byte))
        })
    })
}

fn invalid(property: &str, description: &str) -> ImportPrepError {
    ImportPrepError::Item(SetError::invalid_properties([property], description))
}
