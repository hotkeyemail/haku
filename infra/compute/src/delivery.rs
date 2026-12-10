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
    HELO_HEADER, MAIL_FROM_HEADER, RECEIVED_BY_HEADER, RECEIVED_WITH_HEADER, RECIPIENTS_HEADER,
    RecipientCheck, parse_recipients,
};
use haku_core::{email_address::EmailAddress, message::MessageId};
use haku_protocol::smtp::{TransmissionProtocol, received_header};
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
    let received_at =
        received_at().ok_or_else(|| internal_error("system clock is before the Unix epoch"))?;
    deliver_at(&compute, &headers, body, received_at).await
}

async fn deliver_at(
    compute: &Arc<Compute>,
    headers: &HeaderMap,
    body: Body,
    received_at: i64,
) -> Result<StatusCode, StatusCode> {
    let recipients = recipients(headers).ok_or(StatusCode::BAD_REQUEST)?;
    let smtp = SmtpDetails::from_headers(headers).ok_or(StatusCode::BAD_REQUEST)?;
    let message = read_message_body(compute, body).await?;
    // Derive retry deduplication from the message as received, before stripping
    // forged Authentication-Results or prepending Edge's Received and Compute's
    // Authentication-Results headers (whose timestamps or lookups can differ on retry).
    let fingerprint = DeliveryFingerprint::of(&message);
    let message = haku_auth::strip_authentication_results(&message, &smtp.received_by);
    let authentication_results = compute
        .authenticator
        .authentication_results(&smtp.received_by, smtp.envelope(), &message)
        .await;
    let received = received_header(
        &smtp.helo,
        smtp.client_ip,
        &smtp.received_by,
        smtp.protocol,
        received_at,
    );
    let message = build_message(received, &authentication_results, &message);
    let mut objects: HashMap<InstanceId, MessageObjectKey> = HashMap::new();
    for DeliveryRecipient {
        instance_id,
        address: recipient,
    } in &recipients
    {
        let instance_id = InstanceId::from(*instance_id);
        let message_object =
            get_or_store_message_object(compute, instance_id, &message, &mut objects).await?;
        let new_message = new_message(
            new_message_id()?,
            message_object,
            fingerprint.clone(),
            &message,
            received_at,
        );
        store(compute, instance_id, recipient, &new_message).await?;
    }
    Ok(StatusCode::NO_CONTENT)
}

/// The metadata of a Message Object about to be added to a Mail Account.
pub(crate) fn new_message(
    id: MessageId,
    message_object: MessageObjectKey,
    fingerprint: DeliveryFingerprint,
    message: &[u8],
    received_at: i64,
) -> NewMessage {
    let metadata = MessageMetadata::parse(message);
    NewMessage {
        id,
        message_object,
        fingerprint,
        size: u64::try_from(message.len()).unwrap_or(u64::MAX),
        received_at,
        subject: metadata.subject,
        header_message_id: metadata.message_id,
        references: metadata.references,
        headers: metadata.headers,
        sent_date: metadata.sent_date,
        imap_metadata: haku_protocol::imap::message_metadata(message),
    }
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

fn build_message(received: String, authentication_results: &str, message: &[u8]) -> Vec<u8> {
    let mut combined = received.into_bytes();
    combined.extend_from_slice(authentication_results.as_bytes());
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
        event = "message.stored",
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
    protocol: TransmissionProtocol,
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
            protocol: text(RECEIVED_WITH_HEADER)?.parse().ok()?,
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
pub(crate) mod tests {
    use std::{
        net::{Ipv4Addr, Ipv6Addr},
        sync::Arc,
    };

    use axum::{
        Json,
        body::Body,
        extract::State,
        http::{HeaderMap, HeaderValue, StatusCode},
    };
    use haku_contract::{
        CLIENT_IP_HEADER, DeliveryRecipient, HELO_HEADER, MAIL_FROM_HEADER, MailAccountAccess,
        RECEIVED_BY_HEADER, RECEIVED_WITH_HEADER, RECIPIENTS_HEADER, ReadMessageRequest,
        format_recipients,
    };
    use haku_core::email_address::EmailAddress;
    use haku_protocol::smtp::TransmissionProtocol;
    use haku_storage::{InstanceDatabases, InstanceId, MessageObjectKey, MessageStorage};
    use sqlx::postgres::PgPoolOptions;
    use tokio::sync::broadcast;

    use super::{MessageMetadata, SmtpDetails, deliver_at, deliver_message, recipients};
    use crate::{Compute, access};

    const INSTANCE: u128 = 7;

    fn instance() -> InstanceId {
        InstanceId::from(uuid::Uuid::from_u128(INSTANCE))
    }

    pub(crate) async fn test_compute(
        max_message_size: u64,
    ) -> anyhow::Result<(tempfile::TempDir, Arc<Compute>)> {
        let dir = tempfile::tempdir()?;
        let databases = InstanceDatabases::new(dir.path().join("instances"));
        tokio::fs::create_dir_all(dir.path().join("instances")).await?;
        let message_storage = MessageStorage::new(dir.path().join("messages"));
        let registry = PgPoolOptions::new().connect_lazy("postgres://postgres@127.0.0.1:1/haku")?;
        let (mail_changes, _) = broadcast::channel(8);
        let compute = Arc::new(Compute {
            sending_limits: haku_storage::SendingLimits::default(),
            submission_retention: crate::config::DEFAULT_SUBMISSION_RETENTION,
            outbox: crate::outbox::OutboxPublisher::default(),
            credential_cache: crate::jmap::CredentialCache::new(
                &[0; crate::jmap::CREDENTIAL_CACHE_KEY_LENGTH],
            ),
            routing_revision: tokio::sync::watch::channel(uuid::Uuid::nil()).0,
            registry,
            mail_changes,
            databases,
            message_storage,
            test_message_storage: MessageStorage::new(dir.path().join("test-sends")),
            max_message_size,
            stand_in_password_hash: "stand-in".to_owned(),
            authenticator: haku_auth::Authenticator::with_name_servers(&[])?,
            dkim: crate::dkim::unconfigured(),
            jmap_concurrency: crate::jmap::ConcurrencyLimits::new(&crate::jmap::LIMITS),
        });
        Ok((dir, compute))
    }

    async fn create_mail_account(
        compute: &Compute,
        address: &str,
    ) -> anyhow::Result<MailAccountAccess> {
        let email: EmailAddress = address.parse()?;
        compute
            .databases
            .create_mail_account(instance(), &email, "hash")
            .await?;
        let credential = compute
            .databases
            .mail_account_credential(instance(), &email)
            .await?
            .ok_or_else(|| anyhow::anyhow!("mail account exists"))?;
        Ok(MailAccountAccess {
            instance_id: instance().to_string(),
            mail_account_id: credential.id.as_str().to_owned(),
        })
    }

    fn delivery_headers(
        recipients: &[&str],
        client_ip: &str,
        helo: &str,
        protocol: &str,
    ) -> anyhow::Result<HeaderMap> {
        let delivery_recipients: Vec<DeliveryRecipient> = recipients
            .iter()
            .map(|address| {
                Ok(DeliveryRecipient {
                    instance_id: instance().into(),
                    address: address.parse()?,
                })
            })
            .collect::<anyhow::Result<_>>()?;
        let mut headers = HeaderMap::new();
        headers.insert(
            RECIPIENTS_HEADER,
            HeaderValue::from_str(&format_recipients(&delivery_recipients))?,
        );
        headers.insert(CLIENT_IP_HEADER, HeaderValue::from_str(client_ip)?);
        headers.insert(
            RECEIVED_BY_HEADER,
            HeaderValue::from_static("mx.example.test"),
        );
        headers.insert(RECEIVED_WITH_HEADER, HeaderValue::from_str(protocol)?);
        headers.insert(HELO_HEADER, HeaderValue::from_str(helo)?);
        headers.insert(
            MAIL_FROM_HEADER,
            HeaderValue::from_static("sender@outside.example"),
        );
        Ok(headers)
    }

    async fn read_inbox_messages(
        compute: &Arc<Compute>,
        access: &MailAccountAccess,
    ) -> anyhow::Result<Vec<(MessageObjectKey, Vec<u8>)>> {
        let account_id = access.mail_account_id.parse()?;
        let mailbox = compute
            .databases
            .mailbox_contents(instance(), &account_id, "INBOX")
            .await?
            .ok_or_else(|| anyhow::anyhow!("INBOX exists"))?;
        let mut messages = Vec::with_capacity(mailbox.messages.len());
        for entry in mailbox.messages {
            let key = compute
                .databases
                .mailbox_message(instance(), &account_id, &mailbox.id, entry.uid)
                .await?
                .ok_or_else(|| anyhow::anyhow!("message exists"))?;
            let raw = access::read_message(
                State(Arc::clone(compute)),
                Ok(Json(ReadMessageRequest {
                    mail_account: access.clone(),
                    mailbox_id: mailbox.id.clone(),
                    uid: entry.uid,
                })),
            )
            .await
            .map_err(|status| anyhow::anyhow!("read_message failed with {status}"))?;
            messages.push((key, raw));
        }
        Ok(messages)
    }

    #[test]
    fn smtp_details_need_every_header_and_a_valid_ip() {
        let mut headers = HeaderMap::new();
        headers.insert(CLIENT_IP_HEADER, HeaderValue::from_static("192.0.2.1"));
        headers.insert(
            RECEIVED_BY_HEADER,
            HeaderValue::from_static("mx.example.test"),
        );
        headers.insert(RECEIVED_WITH_HEADER, HeaderValue::from_static("ESMTP"));
        headers.insert(HELO_HEADER, HeaderValue::from_static("client.example"));
        assert!(SmtpDetails::from_headers(&headers).is_none());
        headers.insert(MAIL_FROM_HEADER, HeaderValue::from_static(""));
        assert_eq!(
            SmtpDetails::from_headers(&headers),
            Some(SmtpDetails {
                client_ip: Ipv4Addr::new(192, 0, 2, 1).into(),
                received_by: "mx.example.test".to_owned(),
                protocol: TransmissionProtocol::Esmtp,
                helo: "client.example".to_owned(),
                mail_from: String::new(),
            })
        );
        headers.insert(RECEIVED_WITH_HEADER, HeaderValue::from_static("UNKNOWN"));
        assert!(SmtpDetails::from_headers(&headers).is_none());
        headers.insert(RECEIVED_WITH_HEADER, HeaderValue::from_static("ESMTPS"));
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

    #[tokio::test]
    async fn delivered_message_contains_received_header_and_preserves_existing_trace_headers()
    -> anyhow::Result<()> {
        let (_dir, compute) = test_compute(64 * 1024).await?;
        let access = create_mail_account(&compute, "mail@example.test").await?;
        let existing_tail = "\
            Received: from relay2.outside.example ([203.0.113.2]) by mx1.outside.example with ESMTP; Sun, 6 Dec 2026 19:00:00 +0000\r\n\
            Received: from origin.outside.example ([198.51.100.5]) by relay2.outside.example with ESMTPS; Sun, 6 Dec 2026 18:59:00 +0000\r\n\
            From: sender@outside.example\r\n\
            Subject: Trace test\r\n\
            Message-ID: <trace@outside.example>\r\n\r\nHello trace\r\n";

        let headers = delivery_headers(
            &["mail@example.test"],
            "192.0.2.1",
            "client.example",
            "ESMTP",
        )?;
        let status = deliver_at(&compute, &headers, Body::from(existing_tail), 1_796_589_121)
            .await
            .map_err(|code| anyhow::anyhow!("deliver failed with {code}"))?;
        assert_eq!(status, StatusCode::NO_CONTENT);

        let messages = read_inbox_messages(&compute, &access).await?;
        assert_eq!(messages.len(), 1);
        let stored = std::str::from_utf8(&messages[0].1)?;
        assert!(
            stored.starts_with(
                "Received: from client.example ([192.0.2.1]) by mx.example.test with ESMTP; Sun, 6 Dec 2026 20:32:01 +0000\r\n"
            ),
            "{stored}"
        );
        assert!(
            stored.contains("Authentication-Results: mx.example.test;"),
            "{stored}"
        );
        assert!(stored.ends_with(existing_tail), "{stored}");

        let v6_headers = delivery_headers(
            &["mail@example.test"],
            &Ipv6Addr::new(0x2001, 0x0db8, 0, 0, 0, 0, 0, 1).to_string(),
            "[IPv6:2001:db8::1]",
            "ESMTPS",
        )?;
        let status = deliver_at(
            &compute,
            &v6_headers,
            Body::from("Subject: TLS v6\r\nMessage-ID: <v6@outside.example>\r\n\r\nbody\r\n"),
            1_796_589_181,
        )
        .await
        .map_err(|code| anyhow::anyhow!("deliver failed with {code}"))?;
        assert_eq!(status, StatusCode::NO_CONTENT);
        let messages = read_inbox_messages(&compute, &access).await?;
        assert_eq!(messages.len(), 2);
        let stored_v6 = std::str::from_utf8(&messages[1].1)?;
        assert!(
            stored_v6.starts_with(
                "Received: from [IPv6:2001:db8::1] ([IPv6:2001:db8::1]) by mx.example.test with ESMTPS; Sun, 6 Dec 2026 20:33:01 +0000\r\n"
            ),
            "{stored_v6}"
        );
        Ok(())
    }

    #[tokio::test]
    async fn partial_delivery_retry_delivers_once_per_recipient_and_shares_message_object()
    -> anyhow::Result<()> {
        let (_dir, compute) = test_compute(64 * 1024).await?;
        let alice = create_mail_account(&compute, "alice@example.test").await?;
        let base_message = "\
            Received: from origin.outside.example ([198.51.100.5]) by relay.outside.example with ESMTP; Sun, 6 Dec 2026 18:00:00 +0000\r\n\
            From: sender@outside.example\r\n\
            Subject: Retry test\r\n\
            Message-ID: <retry@outside.example>\r\n\r\nShared body\r\n";

        // Attempt 1 stores for Alice, then fails because Bob does not exist yet.
        let first_headers = delivery_headers(
            &["alice@example.test", "bob@example.test"],
            "192.0.2.1",
            "relay1.outside.example",
            "ESMTP",
        )?;
        let first_status = deliver_at(
            &compute,
            &first_headers,
            Body::from(base_message),
            1_796_589_121,
        )
        .await;
        assert_eq!(first_status, Err(StatusCode::UNPROCESSABLE_ENTITY));

        let bob = create_mail_account(&compute, "bob@example.test").await?;
        let carol = create_mail_account(&compute, "carol@example.test").await?;

        // Attempt 2 arrives later (different timestamp, different peer/helo, and an added
        // upstream Received header) and targets Alice, Bob, and Carol in the same instance.
        let retried_message = format!(
            "Received: from relay2.outside.example ([203.0.113.9]) by mx.example.test with ESMTP; Sun, 6 Dec 2026 20:33:00 +0000\r\n{base_message}"
        );
        let retry_headers = delivery_headers(
            &[
                "alice@example.test",
                "bob@example.test",
                "carol@example.test",
            ],
            "192.0.2.2",
            "relay2.outside.example",
            "ESMTPS",
        )?;
        let retry_status = deliver_at(
            &compute,
            &retry_headers,
            Body::from(retried_message.clone()),
            1_796_589_181,
        )
        .await
        .map_err(|code| anyhow::anyhow!("retry failed with {code}"))?;
        assert_eq!(retry_status, StatusCode::NO_CONTENT);

        let alice_messages = read_inbox_messages(&compute, &alice).await?;
        let bob_messages = read_inbox_messages(&compute, &bob).await?;
        let carol_messages = read_inbox_messages(&compute, &carol).await?;
        assert_eq!(alice_messages.len(), 1);
        assert_eq!(bob_messages.len(), 1);
        assert_eq!(carol_messages.len(), 1);
        let account_id = bob.mail_account_id.parse()?;
        let mailbox = compute
            .databases
            .mailbox_contents(instance(), &account_id, "INBOX")
            .await?
            .ok_or_else(|| anyhow::anyhow!("INBOX exists"))?;
        let haku_core::message::ImapMetadata {
            envelope,
            body_structure,
        } = haku_protocol::imap::message_metadata(&bob_messages[0].1);
        assert_eq!(mailbox.messages[0].envelope.as_ref(), Some(&envelope));
        assert_eq!(
            mailbox.messages[0].body_structure.as_ref(),
            Some(&body_structure)
        );

        assert_eq!(bob_messages[0].0, carol_messages[0].0);
        let bob_stored = std::str::from_utf8(&bob_messages[0].1)?;
        assert!(
            bob_stored.starts_with(
                "Received: from relay2.outside.example ([192.0.2.2]) by mx.example.test with ESMTPS; Sun, 6 Dec 2026 20:33:01 +0000\r\n"
            ),
            "{bob_stored}"
        );
        assert!(bob_stored.ends_with(&retried_message), "{bob_stored}");

        // Alice kept her original copy from the first attempt without duplication.
        let alice_stored = std::str::from_utf8(&alice_messages[0].1)?;
        assert!(
            alice_stored.starts_with(
                "Received: from relay1.outside.example ([192.0.2.1]) by mx.example.test with ESMTP; Sun, 6 Dec 2026 20:32:01 +0000\r\n"
            ),
            "{alice_stored}"
        );
        assert!(alice_stored.ends_with(base_message), "{alice_stored}");
        Ok(())
    }

    #[tokio::test]
    async fn deliver_message_accepts_exact_max_size_payload_with_trace_headers()
    -> anyhow::Result<()> {
        let raw = b"Subject: Max size\r\nMessage-ID: <max@outside.example>\r\n\r\nBody\r\n";
        let (_dir, compute) = test_compute(u64::try_from(raw.len())?).await?;
        let access = create_mail_account(&compute, "mail@example.test").await?;
        let headers = delivery_headers(
            &["mail@example.test"],
            "192.0.2.1",
            "client.example",
            "SMTP",
        )?;
        let status = deliver_message(State(Arc::clone(&compute)), headers, Body::from(&raw[..]))
            .await
            .map_err(|code| anyhow::anyhow!("deliver_message failed with {code}"))?;
        assert_eq!(status, StatusCode::NO_CONTENT);
        let messages = read_inbox_messages(&compute, &access).await?;
        assert_eq!(messages.len(), 1);
        let stored = std::str::from_utf8(&messages[0].1)?;
        assert!(stored.starts_with(
            "Received: from client.example ([192.0.2.1]) by mx.example.test with SMTP; "
        ));
        assert!(stored.ends_with(std::str::from_utf8(raw)?));
        Ok(())
    }

    #[tokio::test]
    async fn delivery_strips_own_authserv_id_and_preserves_others() -> anyhow::Result<()> {
        let (_dir, compute) = test_compute(1024 * 1024).await?;
        let access = create_mail_account(&compute, "inbox@example.test").await?;
        let headers = delivery_headers(
            &["inbox@example.test"],
            "192.0.2.1",
            "mail.outside.test",
            "ESMTP",
        )?;

        let inbound = b"Authentication-Results: mx.example.test; spf=pass (forged-inline)\r\n\
            Authentication-Results: (forged-folded)\r\n\
            \tMX.EXAMPLE.TEST; dkim=pass\r\n\
            Authentication-Results: relay.outside.test; dkim=pass\r\n\
            From: sender@outside.test\r\n\
            Subject: hello\r\n\
            Message-ID: <msg@outside.test>\r\n\r\n\
            body\r\n";

        let status = deliver_message(
            State(Arc::clone(&compute)),
            headers,
            Body::from(inbound.as_slice()),
        )
        .await
        .map_err(|code| anyhow::anyhow!("delivery failed: {code}"))?;
        assert_eq!(status, StatusCode::NO_CONTENT);

        let messages = read_inbox_messages(&compute, &access).await?;
        assert_eq!(messages.len(), 1);
        let stored_text = std::str::from_utf8(&messages[0].1)?;

        assert!(
            stored_text.starts_with(
                "Received: from mail.outside.test ([192.0.2.1]) by mx.example.test with ESMTP; "
            ),
            "{stored_text}"
        );
        assert!(
            stored_text.contains("\r\nAuthentication-Results: mx.example.test;"),
            "{stored_text}"
        );
        assert!(
            stored_text.contains("Authentication-Results: relay.outside.test; dkim=pass"),
            "{stored_text}"
        );
        assert!(!stored_text.contains("forged-inline"), "{stored_text}");
        assert!(!stored_text.contains("forged-folded"), "{stored_text}");
        assert_eq!(
            stored_text
                .to_ascii_lowercase()
                .matches("authentication-results: mx.example.test;")
                .count(),
            1,
            "{stored_text}"
        );
        Ok(())
    }
}
