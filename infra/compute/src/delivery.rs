//! Edge's operations: checking recipients and storing received messages.

use std::{
    collections::HashMap,
    net::IpAddr,
    sync::Arc,
    time::{SystemTime, UNIX_EPOCH},
};

use axum::{
    Json,
    body::{Body, to_bytes},
    extract::State,
    http::{HeaderMap, StatusCode},
};
use haku_auth::Envelope;
use haku_contract::{
    CLIENT_IP_HEADER, CheckRecipientRequest, CheckRecipientResponse, DeliveryRecipient,
    HELO_HEADER, MAIL_FROM_HEADER, RECEIVED_BY_HEADER, RECIPIENTS_HEADER, RecipientCheck,
    parse_recipients,
};
use haku_core::{email_address::EmailAddress, message::MessageId};
use haku_storage::{DeliveryFingerprint, InstanceId, MessageObjectKey, NewMessage};
use mail_parser::MessageParser;

use crate::{Compute, internal_error, internal_error_caused_by};

/// Allows one address encoded as JSON.
pub(crate) const CHECK_RECIPIENT_BODY_LIMIT: usize = 1024;

pub(crate) async fn check_recipient(
    State(compute): State<Arc<Compute>>,
    request: Result<Json<CheckRecipientRequest>, axum::extract::rejection::JsonRejection>,
) -> Result<Json<CheckRecipientResponse>, StatusCode> {
    let Json(request) = request.map_err(|rejection| rejection.status())?;
    let Some(instance_id) = compute.route(request.address.domain()).await? else {
        return Ok(Json(CheckRecipientResponse {
            recipient: RecipientCheck::NotRouted,
            instance_id: None,
        }));
    };
    let exists = compute
        .databases
        .mail_account_exists(instance_id, &request.address)
        .await
        .map_err(|cause| internal_error_caused_by("cannot look up a recipient", cause))?;
    Ok(Json(CheckRecipientResponse {
        recipient: if exists {
            RecipientCheck::Accepted
        } else {
            RecipientCheck::UnknownMailAccount
        },
        instance_id: Some(instance_id.into()),
    }))
}

/// Stores the message for every recipient, answering success only once all are durable.
///
/// Edge names each recipient's instance, so delivery does not read the platform registry and
/// keeps working while PostgreSQL is unreachable.
pub(crate) async fn deliver_message(
    State(compute): State<Arc<Compute>>,
    headers: HeaderMap,
    body: Body,
) -> Result<StatusCode, StatusCode> {
    let recipients = recipients(&headers).ok_or(StatusCode::BAD_REQUEST)?;
    let smtp = SmtpDetails::from_headers(&headers).ok_or(StatusCode::BAD_REQUEST)?;
    let message = read_message_body(&compute, body).await?;
    let received_at =
        received_at().ok_or_else(|| internal_error("system clock is before the Unix epoch"))?;
    let authentication_results = compute
        .authenticator
        .authentication_results(&smtp.received_by, smtp.envelope(), &message)
        .await;
    let message = build_message_with_auth(authentication_results, &message);
    let metadata = MessageMetadata::parse(&message);
    let fingerprint = DeliveryFingerprint::of(&message);
    let mut objects: HashMap<InstanceId, MessageObjectKey> = HashMap::new();
    for DeliveryRecipient {
        instance_id,
        address: recipient,
    } in &recipients
    {
        let instance_id = InstanceId::from(*instance_id);
        let message_object =
            get_or_store_message_object(&compute, instance_id, &message, &mut objects).await?;
        let new_message = NewMessage {
            id: new_message_id()?,
            message_object,
            fingerprint: fingerprint.clone(),
            size: u64::try_from(message.len()).unwrap_or(u64::MAX),
            received_at,
            subject: metadata.subject.clone(),
            header_message_id: metadata.message_id.clone(),
            references: metadata.references.clone(),
            headers: metadata.headers.clone(),
            sent_date: metadata.sent_date.clone(),
        };
        store(&compute, instance_id, recipient, &new_message).await?;
    }
    Ok(StatusCode::NO_CONTENT)
}

async fn read_message_body(compute: &Arc<Compute>, body: Body) -> Result<Vec<u8>, StatusCode> {
    let limit = usize::try_from(compute.max_message_size).unwrap_or(usize::MAX);
    to_bytes(body, limit)
        .await
        .map(|bytes| bytes.to_vec())
        .map_err(|_body_error| StatusCode::BAD_REQUEST)
}

pub(crate) fn received_at() -> Option<i64> {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .ok()
        .and_then(|elapsed| i64::try_from(elapsed.as_secs()).ok())
}

fn build_message_with_auth(authentication_results: String, message: &[u8]) -> Vec<u8> {
    let mut combined = authentication_results.into_bytes();
    combined.extend_from_slice(message);
    combined
}

async fn get_or_store_message_object(
    compute: &Compute,
    instance_id: InstanceId,
    message: &[u8],
    objects: &mut HashMap<InstanceId, MessageObjectKey>,
) -> Result<MessageObjectKey, StatusCode> {
    if let Some(key) = objects.get(&instance_id) {
        return Ok(key.clone());
    }
    let key = compute
        .message_storage
        .put(instance_id, message)
        .await
        .map_err(|cause| internal_error_caused_by("cannot store a message object", cause))?;
    objects.insert(instance_id, key.clone());
    Ok(key)
}

async fn store(
    compute: &Compute,
    instance_id: InstanceId,
    recipient: &EmailAddress,
    message: &NewMessage,
) -> Result<(), StatusCode> {
    let stored = compute
        .databases
        .deliver_message(instance_id, recipient, message)
        .await
        .map_err(|cause| internal_error_caused_by("cannot store message metadata", cause))?
        .ok_or(StatusCode::UNPROCESSABLE_ENTITY)?;
    crate::changes::publish(&compute.registry, instance_id).await;
    tracing::info!(
        %instance_id,
        message_id = %stored.id,
        thread_id = %stored.thread_id,
        uid = stored.uid.get(),
        "message stored"
    );
    Ok(())
}

pub(crate) fn new_uuid() -> Result<uuid::Uuid, StatusCode> {
    let mut bytes = [0; 16];
    getrandom::fill(&mut bytes)
        .map_err(|cause| internal_error_caused_by("cannot generate a random identifier", cause))?;
    Ok(uuid::Builder::from_random_bytes(bytes).into_uuid())
}

pub(crate) fn new_message_id() -> Result<MessageId, StatusCode> {
    Ok(MessageId::from(new_uuid()?))
}

/// The SMTP details Edge sends with a message.
#[derive(Debug, Eq, PartialEq)]
struct SmtpDetails {
    client_ip: IpAddr,
    received_by: String,
    helo: String,
    mail_from: String,
}

impl SmtpDetails {
    fn from_headers(headers: &HeaderMap) -> Option<Self> {
        let text =
            |name: &str| -> Option<String> { Some(headers.get(name)?.to_str().ok()?.to_owned()) };
        Some(Self {
            client_ip: text(CLIENT_IP_HEADER)?.parse().ok()?,
            received_by: text(RECEIVED_BY_HEADER)?,
            helo: text(HELO_HEADER)?,
            mail_from: text(MAIL_FROM_HEADER)?,
        })
    }

    fn envelope(&self) -> Envelope<'_> {
        Envelope {
            client_ip: self.client_ip,
            helo: &self.helo,
            mail_from: &self.mail_from,
        }
    }
}

/// Reads the recipients header, with each recipient's instance.
fn recipients(headers: &HeaderMap) -> Option<Vec<DeliveryRecipient>> {
    parse_recipients(headers.get(RECIPIENTS_HEADER)?.to_str().ok()?)
}

/// The headers and metadata extracted from a stored RFC 5322 message.
#[derive(Debug, Default, Eq, PartialEq)]
pub(crate) struct MessageMetadata {
    pub(crate) subject: Option<String>,
    pub(crate) message_id: Option<String>,
    pub(crate) references: Vec<String>,
    pub(crate) headers: Vec<(String, String)>,
    pub(crate) sent_date: Option<String>,
}

impl MessageMetadata {
    pub(crate) fn parse(message: &[u8]) -> Self {
        let Some(parsed) = MessageParser::new().parse_headers(message) else {
            return Self::default();
        };
        let mut references: Vec<String> = Vec::new();
        for id in parsed
            .in_reply_to()
            .iter()
            .flat_map(mail_parser::TextList::iter)
            .chain(
                parsed
                    .references()
                    .iter()
                    .flat_map(mail_parser::TextList::iter),
            )
        {
            if !references.iter().any(|known| known == id) {
                references.push(id.to_owned());
            }
        }
        let headers = parsed
            .headers()
            .iter()
            .map(|header| {
                let name = header.name().as_str().to_ascii_lowercase();
                let value = header
                    .parse_as(mail_parser::HeaderForm::Text)
                    .value()
                    .as_text()
                    .unwrap_or_default()
                    .to_owned();
                (name, value)
            })
            .collect();
        let sent_date = parsed
            .date()
            .filter(mail_parser::DateTime::is_valid)
            .map(|date| format!("{:04}-{:02}-{:02}", date.year, date.month, date.day));
        Self {
            subject: parsed.subject().map(str::to_owned),
            message_id: parsed.message_id().map(str::to_owned),
            references,
            headers,
            sent_date,
        }
    }
}

#[cfg(test)]
mod tests {
    use std::net::Ipv4Addr;

    use axum::http::{HeaderMap, HeaderValue};
    use haku_contract::{
        CLIENT_IP_HEADER, HELO_HEADER, MAIL_FROM_HEADER, RECEIVED_BY_HEADER, RECIPIENTS_HEADER,
    };

    use super::{MessageMetadata, SmtpDetails, recipients};

    #[test]
    fn smtp_details_need_every_header_and_a_valid_ip() {
        let mut headers = HeaderMap::new();
        headers.insert(CLIENT_IP_HEADER, HeaderValue::from_static("192.0.2.1"));
        headers.insert(
            RECEIVED_BY_HEADER,
            HeaderValue::from_static("mx.example.test"),
        );
        headers.insert(HELO_HEADER, HeaderValue::from_static("client.example"));
        assert!(SmtpDetails::from_headers(&headers).is_none());
        headers.insert(MAIL_FROM_HEADER, HeaderValue::from_static(""));
        assert_eq!(
            SmtpDetails::from_headers(&headers),
            Some(SmtpDetails {
                client_ip: Ipv4Addr::new(192, 0, 2, 1).into(),
                received_by: "mx.example.test".to_owned(),
                helo: "client.example".to_owned(),
                mail_from: String::new(),
            })
        );
        headers.insert(CLIENT_IP_HEADER, HeaderValue::from_static("not an ip"));
        assert!(SmtpDetails::from_headers(&headers).is_none());
    }

    #[test]
    fn threading_headers_collect_reply_references_once() {
        let headers = MessageMetadata::parse(
            b"Subject: =?utf-8?q?Re:_caf=C3=A9?=\r\nMessage-ID: <3@example.test>\r\n\
              In-Reply-To: <2@example.test>\r\n\
              References: <1@example.test> <2@example.test>\r\n\r\nbody\r\n",
        );
        assert_eq!(headers.subject.as_deref(), Some("Re: café"));
        assert_eq!(headers.message_id.as_deref(), Some("3@example.test"));
        assert_eq!(headers.references, ["2@example.test", "1@example.test"]);
    }

    #[test]
    fn message_without_headers_has_no_threading_keys() {
        assert_eq!(MessageMetadata::parse(b""), MessageMetadata::default());
    }

    #[test]
    fn recipients_header_names_each_instance() {
        let mut headers = HeaderMap::new();
        assert!(recipients(&headers).is_none());
        headers.insert(
            RECIPIENTS_HEADER,
            HeaderValue::from_static(
                "00000000-0000-0000-0000-000000000001:a@example.test,\
                 00000000-0000-0000-0000-000000000001:b@example.test",
            ),
        );
        assert_eq!(recipients(&headers).map(|list| list.len()), Some(2));
        headers.insert(
            RECIPIENTS_HEADER,
            HeaderValue::from_static("a@example.test,b@example.test"),
        );
        assert!(recipients(&headers).is_none());
    }
}
