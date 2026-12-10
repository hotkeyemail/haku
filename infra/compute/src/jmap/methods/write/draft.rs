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
use mail_builder::{MessageBuilder, headers::address::Address, mime::MimePart};
use serde::Deserialize;
use serde_json::{Value, json};

use super::{ImportPrepError, Reader, server_fail_caused_by};

/// Bound the recursion independently of the size limit on a JMAP request.
const MAX_MIME_DEPTH: usize = 32;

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
    body_values: std::collections::BTreeMap<String, BodyValue>,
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
            builder = builder.body(self.part(&mut body, part, 0).await?);
        } else {
            builder = builder.body(self.simple_body(&mut body).await?);
        }
        let mut bytes = builder.write_to_vec().map_err(|cause| {
            ImportPrepError::Method(server_fail_caused_by("cannot compose draft", cause))
        })?;
        ensure_final_crlf(&mut bytes);
        if !bytes.is_ascii() {
            return Err(invalid("bodyStructure", "draft must use 7-bit MIME"));
        }
        Ok(bytes)
    }

    fn headers(&self, id: MessageId, now: i64) -> Result<MessageBuilder<'_>, ImportPrepError> {
        let sent_at = self
            .sent_at
            .as_deref()
            .map(parse_utc_date)
            .transpose()
            .map_err(|_invalid| invalid("sentAt", "sentAt must be a UTCDate"))?
            .unwrap_or(now);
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
                if !ids.iter().all(|id| id.parse::<EmailAddress>().is_ok()) {
                    return Err(invalid(property, "invalid Message-ID"));
                }
                builder = builder.header(
                    header,
                    mail_builder::headers::message_id::MessageId::from(
                        ids.iter().map(String::as_str).collect::<Vec<_>>(),
                    ),
                );
            } else if property == "messageId" {
                builder = builder.message_id(format!("{id}@haku.invalid"));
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
            if let Some(parts) = parts {
                let [part] = parts.as_slice() else {
                    return Err(invalid(property, "expected one body part"));
                };
                if part
                    .media_type
                    .as_deref()
                    .is_some_and(|media_type| media_type != kind)
                {
                    return Err(invalid(property, "unexpected body part media type"));
                }
                alternatives.push(self.leaf(draft, part, kind).await?);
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
            let mime = self.part(draft, part, 0).await?;
            parts.push(if part.disposition.is_none() {
                mime.attachment(part.name.as_deref().unwrap_or_default())
            } else {
                mime
            });
        }
        Ok(MimePart::new("multipart/mixed", parts))
    }

    async fn part<'a>(
        &'a self,
        draft: &mut DraftBlobs<'_, '_>,
        part: &'a Part,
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
                || !kind.starts_with("multipart/")
                || !valid_media_type(kind)
                || part.value_id.is_some()
                || part.blob_id.is_some()
            {
                return Err(invalid("bodyStructure", "invalid multipart body"));
            }
            let mut parts = Vec::with_capacity(children.len());
            for child in children {
                parts.push(Box::pin(self.part(draft, child, depth + 1)).await?);
            }
            return part.decorate(MimePart::new(kind, parts));
        }
        self.leaf(draft, part, kind).await
    }

    async fn leaf<'a>(
        &'a self,
        draft: &mut DraftBlobs<'_, '_>,
        part: &'a Part,
        kind: &'a str,
    ) -> Result<MimePart<'a>, ImportPrepError> {
        if !valid_media_type(kind) || kind.starts_with("multipart/") || part.sub_parts.is_some() {
            return Err(invalid("bodyStructure", "invalid leaf media type"));
        }
        let mime = match (&part.value_id, &part.blob_id) {
            (Some(id), None)
                if part.charset.is_none() && part.size.is_none() && kind.starts_with("text/") =>
            {
                let value = self
                    .body_values
                    .get(id)
                    .filter(|value| !value.is_encoding_problem && !value.is_truncated)
                    .ok_or_else(|| invalid("bodyValues", "missing or incomplete body value"))?;
                MimePart::new(kind, value.value.as_str())
            }
            (None, Some(blob)) => {
                let bytes = draft.read_blob(blob).await?;
                let mut content_type = mail_builder::headers::content_type::ContentType::new(kind);
                if let Some(charset) = safe_header("charset", part.charset.as_deref())? {
                    content_type = content_type.attribute("charset", charset);
                }
                MimePart::new(content_type, bytes)
            }
            _ => return Err(invalid("bodyStructure", "expected a partId or blobId")),
        };
        part.decorate(mime)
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
    fn decorate<'a>(&'a self, mut part: MimePart<'a>) -> Result<MimePart<'a>, ImportPrepError> {
        let name = safe_header("name", self.name.as_deref())?;
        part = match self.disposition.as_deref() {
            Some("inline") => part.inline(),
            Some("attachment") => part.attachment(name.unwrap_or_default()),
            None => part,
            Some(_) => return Err(invalid("disposition", "unsupported disposition")),
        };
        if let Some(cid) = safe_header("cid", self.cid.as_deref())? {
            if cid.parse::<EmailAddress>().is_err() {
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
