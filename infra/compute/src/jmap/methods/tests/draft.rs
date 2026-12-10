//! The bytes `Email/set` composes for drafts.

use anyhow::{Context, Result};
use mail_parser::MessageParser;
use serde_json::{Map, Value, json};

use super::{Fixture, instance, seed_upload};

/// Creates one draft and returns its `Email/set` response.
async fn create(fixture: &Fixture, mut draft: Value) -> Result<Value> {
    let mailbox = fixture
        .databases
        .mailboxes(instance(), &fixture.mail_account_id)
        .await?
        .mailboxes
        .remove(0)
        .id;
    let mut mailboxes = Map::new();
    mailboxes.insert(mailbox, Value::Bool(true));
    draft["mailboxIds"] = Value::Object(mailboxes);
    let mut responses = fixture
        .request(json!([
            ["Email/set", {"accountId": fixture.account(), "create": {"draft": draft}}, "s"]
        ]))
        .await?;
    Ok(responses.remove(0)[1].take())
}

/// Creates one draft that must succeed and returns its stored bytes.
async fn compose(fixture: &Fixture, draft: Value) -> Result<Vec<u8>> {
    let response = create(fixture, draft).await?;
    let blob = response["created"]["draft"]["blobId"]
        .as_str()
        .with_context(|| format!("no draft in {response}"))?
        .parse()?;
    let raw = fixture.message_storage.get(instance(), &blob).await?;
    assert_seven_bit(&raw)?;
    Ok(raw)
}

/// RFC 2045 section 2.7: short CRLF-terminated lines of ASCII without NUL.
fn assert_seven_bit(raw: &[u8]) -> Result<()> {
    assert!(raw.is_ascii() && !raw.contains(&0), "not 7-bit data");
    let mut rest = std::str::from_utf8(raw)?
        .strip_suffix("\r\n")
        .context("no final CRLF")?
        .split("\r\n");
    assert!(
        rest.all(|line| line.len() <= 998 && !line.contains(['\r', '\n'])),
        "bare CR or LF, or an overlong line: {:?}",
        String::from_utf8_lossy(raw)
    );
    Ok(())
}

#[tokio::test]
async fn body_values_become_crlf_lines_whatever_line_endings_the_client_sends() -> Result<()> {
    let fixture = Fixture::new().await?;
    for (value, expected) in [
        ("one\rtwo\nthree\r\nfour", "one\r\ntwo\r\nthree\r\nfour"),
        // A non-ASCII body takes the quoted-printable path.
        ("é\r\n\nfin\ré", "é\r\n\r\nfin\r\né"),
    ] {
        let raw = compose(
            &fixture,
            json!({
                "textBody": [{"partId": "text"}],
                "bodyValues": {"text": {"value": value}},
            }),
        )
        .await?;
        let message = MessageParser::new().parse(&raw).context("invalid MIME")?;
        assert_eq!(
            message
                .body_text(0)
                .as_deref()
                .map(|body| body.trim_end_matches(['\r', '\n'])),
            Some(expected)
        );
    }
    Ok(())
}

#[tokio::test]
async fn blob_parts_keep_their_octets() -> Result<()> {
    let fixture = Fixture::new().await?;
    let content: &[u8] = b"lone\rCR, lone\nLF and a NUL\0 octet";
    let blob = seed_upload(&fixture, content).await?;
    let raw = compose(
        &fixture,
        json!({
            "attachments": [{"blobId": blob, "type": "text/csv", "name": "table.csv"}],
        }),
    )
    .await?;
    let message = MessageParser::new().parse(&raw).context("invalid MIME")?;
    let attachment = message.attachments().next().context("no attachment")?;
    assert_eq!(attachment.decoded().as_ref(), content);
    assert_eq!(attachment.attachment_name(), Some("table.csv"));
    Ok(())
}

#[tokio::test]
async fn a_part_keeps_its_name_whatever_its_disposition() -> Result<()> {
    let fixture = Fixture::new().await?;
    let blob = seed_upload(&fixture, b"image bytes").await?;
    for disposition in [json!("inline"), Value::Null] {
        let raw = compose(
            &fixture,
            json!({"bodyStructure": {
                "blobId": blob, "type": "image/png", "name": "chart.png",
                "disposition": disposition,
            }}),
        )
        .await?;
        let message = MessageParser::new().parse(&raw).context("invalid MIME")?;
        assert_eq!(
            message.root_part().attachment_name(),
            Some("chart.png"),
            "disposition {disposition}"
        );
    }
    Ok(())
}

#[tokio::test]
async fn an_attached_message_is_carried_without_a_transfer_encoding() -> Result<()> {
    let fixture = Fixture::new().await?;
    // RFC 2046 section 5.2.1 forbids base64 and quoted-printable on message/rfc822.
    let content = "From: a@example.net\r\nSubject: Inner\r\n\r\nBody\r\n";
    let blob = seed_upload(&fixture, content.as_bytes()).await?;
    let raw = compose(
        &fixture,
        json!({"attachments": [{"blobId": blob, "type": "message/rfc822"}]}),
    )
    .await?;
    let text = String::from_utf8(raw)?;
    assert!(
        text.contains("Content-Type: message/rfc822\r\nContent-Transfer-Encoding: 7bit\r\n")
            && text.contains(&format!("\r\n\r\n{content}")),
        "{text}"
    );

    let blob = seed_upload(&fixture, "Subject: é\r\n\r\nBody\r\n".as_bytes()).await?;
    let response = create(
        &fixture,
        json!({"attachments": [{"blobId": blob, "type": "message/rfc822"}]}),
    )
    .await?;
    assert_eq!(
        response["notCreated"]["draft"]["type"], "invalidProperties",
        "{response}"
    );
    Ok(())
}

#[tokio::test]
async fn a_reply_keeps_the_original_ids_and_the_clients_time_zone() -> Result<()> {
    let fixture = Fixture::new().await?;
    // Message-IDs from other servers are not always valid addresses.
    let original = "20260101.ABC$1@mail_host";
    let raw = compose(
        &fixture,
        json!({
            "from": [{"email": "reader@example.test"}],
            "inReplyTo": [original],
            "references": [original],
            "sentAt": "2026-01-02T03:04:05+02:00",
        }),
    )
    .await?;
    let message = MessageParser::new().parse(&raw).context("invalid MIME")?;
    assert_eq!(
        message.in_reply_to().and_then(|ids| ids.first()),
        Some(original)
    );
    assert_eq!(
        message.date().map(|date| date.to_timestamp()),
        Some(1_767_315_845)
    );
    assert!(
        message
            .message_id()
            .is_some_and(|id| id.ends_with("@example.test")),
        "{:?}",
        message.message_id()
    );
    Ok(())
}

#[tokio::test]
async fn header_values_that_cannot_make_valid_lines_are_refused() -> Result<()> {
    let fixture = Fixture::new().await?;
    for draft in [
        json!({"inReplyTo": ["two words@example.net"]}),
        json!({"inReplyTo": ["close>@example.net"]}),
        json!({"messageId": [format!("{}@example.net", "a".repeat(1000))]}),
        json!({"textBody": [{"partId": "text"}], "bodyValues": {"text": {"value": "nul\u{0}"}}}),
    ] {
        let response = create(&fixture, draft).await?;
        assert_eq!(
            response["notCreated"]["draft"]["type"], "invalidProperties",
            "{response}"
        );
    }
    Ok(())
}

#[tokio::test]
async fn body_values_may_be_null() -> Result<()> {
    let fixture = Fixture::new().await?;
    compose(&fixture, json!({"subject": "Empty", "bodyValues": null})).await?;
    Ok(())
}

#[tokio::test]
async fn empty_body_lists_make_an_empty_body() -> Result<()> {
    let fixture = Fixture::new().await?;
    for draft in [json!({"textBody": []}), json!({"htmlBody": []})] {
        let raw = compose(&fixture, draft).await?;
        let message = MessageParser::new().parse(&raw).context("invalid MIME")?;
        assert_eq!(message.body_text(0).as_deref(), Some(""));
    }
    Ok(())
}

#[tokio::test]
async fn a_text_part_may_only_name_the_utf_8_charset() -> Result<()> {
    let fixture = Fixture::new().await?;
    let draft = |charset: &str| {
        json!({
            "textBody": [{"partId": "text", "charset": charset}],
            "bodyValues": {"text": {"value": "é"}},
        })
    };
    for charset in ["utf-8", "UTF-8"] {
        let raw = compose(&fixture, draft(charset)).await?;
        let message = MessageParser::new().parse(&raw).context("invalid MIME")?;
        assert_eq!(message.body_text(0).as_deref(), Some("é"));
    }
    let response = create(&fixture, draft("iso-8859-1")).await?;
    let refusal = &response["notCreated"]["draft"];
    assert_eq!(refusal["type"], "invalidProperties", "{response}");
    assert_eq!(refusal["properties"], json!(["charset"]), "{response}");
    Ok(())
}

#[tokio::test]
async fn media_types_are_compared_without_regard_to_case() -> Result<()> {
    let fixture = Fixture::new().await?;
    let values = json!({"text": {"value": "é"}, "html": {"value": "<p>é</p>"}});
    for draft in [
        json!({
            "textBody": [{"partId": "text", "type": "Text/Plain"}],
            "htmlBody": [{"partId": "html", "type": "TEXT/HTML"}],
            "bodyValues": values,
        }),
        json!({
            "bodyStructure": {"type": "Multipart/Alternative", "subParts": [
                {"partId": "text", "type": "TEXT/plain"},
                {"partId": "html", "type": "Text/HTML"},
            ]},
            "bodyValues": values,
        }),
    ] {
        let raw = compose(&fixture, draft).await?;
        let message = MessageParser::new().parse(&raw).context("invalid MIME")?;
        assert_eq!(message.body_text(0).as_deref(), Some("é"));
        assert_eq!(message.body_html(0).as_deref(), Some("<p>é</p>"));
    }
    // A multipart type cannot describe a leaf, however it is spelled.
    let blob = seed_upload(&fixture, b"leaf").await?;
    let response = create(
        &fixture,
        json!({"bodyStructure": {"blobId": blob, "type": "MULTIPART/MIXED"}}),
    )
    .await?;
    assert_eq!(
        response["notCreated"]["draft"]["type"], "invalidProperties",
        "{response}"
    );
    Ok(())
}
