//! The RFC 3464-style notice a sender gets for a recipient Haku stopped trying.

use haku_core::{
    delivery::{Outcome, RecipientDelivery, TerminalReason},
    email_address::EmailAddress,
    submission::SubmissionId,
};
use haku_protocol::notice::{FailureNotice, failure_notice};
use mail_parser::MessageParser;

type Result<T> = std::result::Result<T, Box<dyn std::error::Error>>;

const SUBMISSION: &str = "0f8fad5b-d9cb-469f-a165-70867728950e";

fn rejected() -> RecipientDelivery {
    RecipientDelivery {
        outcome: Outcome::ConfirmedFailed,
        terminal_reason: Some(TerminalReason::PermanentFailure),
        stage: Some("rcpt".into()),
        reason: Some("rejected".into()),
        smtp_code: Some(550),
        enhanced_status: Some("5.1.1".into()),
        smtp_reply_summary: Some("No such user é".into()),
    }
}

fn compose(delivery: &RecipientDelivery, subject: Option<&str>) -> Result<String> {
    let sender: EmailAddress = "sender@example.test".parse()?;
    let id: SubmissionId = SUBMISSION.parse()?;
    let recipient: EmailAddress = "gone@remote.test".parse()?;
    Ok(String::from_utf8(failure_notice(&FailureNotice {
        submission_id: id,
        position: 3,
        mail_account: &sender,
        recipient: &recipient,
        accepted_at: 1_700_000_000,
        created_at: 1_700_000_100,
        original_message_id: Some("original@example.test"),
        original_subject: subject,
        delivery,
    }))?)
}

#[test]
fn the_notice_is_a_delivery_report_naming_the_message_recipient_and_reason() -> Result<()> {
    let notice = compose(&rejected(), Some("Quarterly plan"))?;
    let message = MessageParser::new().parse(&notice).ok_or("unparsable")?;
    let content_type = message.content_type().ok_or("no Content-Type")?;
    assert_eq!(
        (
            content_type.ctype(),
            content_type.subtype(),
            content_type.attribute("report-type")
        ),
        ("multipart", Some("report"), Some("delivery-status"))
    );
    let parts: Vec<_> = message
        .parts()
        .skip(1)
        .filter_map(|part| part.content_type())
        .map(|kind| format!("{}/{}", kind.ctype(), kind.subtype().unwrap_or_default()))
        .collect();
    assert_eq!(parts[..2], ["text/plain", "message/delivery-status"]);
    assert_eq!(
        message.message_id(),
        Some(format!("{SUBMISSION}.3.notice@example.test").as_str())
    );
    for line in [
        "Auto-Submitted: auto-replied",
        "Reporting-MTA: dns; example.test",
        "X-Haku-Original-Message-ID: <original@example.test>",
        &format!("X-Haku-Submission-ID: {SUBMISSION}"),
        "Final-Recipient: rfc822; gone@remote.test",
        "Action: failed",
        "Status: 5.1.1",
        "Diagnostic-Code: smtp; 550 No such user ?",
        "Subject: Quarterly plan",
    ] {
        assert!(
            notice.lines().any(|found| found.trim() == line),
            "{line}\n{notice}"
        );
    }
    assert!(notice.ends_with("\r\n"));
    assert!(!notice.replace("\r\n", "").contains(['\r', '\n']));
    Ok(())
}

#[test]
fn an_unconfirmed_notice_never_claims_the_message_was_not_delivered() -> Result<()> {
    let unconfirmed = RecipientDelivery {
        outcome: Outcome::Unconfirmed,
        ..rejected()
    };
    let notice = compose(&unconfirmed, None)?;
    assert!(
        notice.contains("may or may not have been delivered"),
        "{notice}"
    );
    assert!(!notice.contains("was not delivered"), "{notice}");
    // A 5.x.x status would tell the sender's software the failure is certain.
    assert!(notice.contains("Status: 4.0.0\r\n"), "{notice}");
    Ok(())
}

#[test]
fn an_exhausted_retry_window_reports_expiry_without_a_server_reply() -> Result<()> {
    let exhausted = RecipientDelivery {
        outcome: Outcome::RetryExhausted,
        terminal_reason: Some(TerminalReason::RetryWindowExpired),
        stage: None,
        reason: None,
        smtp_code: None,
        enhanced_status: None,
        smtp_reply_summary: None,
    };
    let notice = compose(&exhausted, None)?;
    assert!(notice.contains("Status: 4.4.7\r\n"), "{notice}");
    assert!(!notice.contains("Diagnostic-Code"), "{notice}");
    Ok(())
}

#[test]
fn a_hostile_subject_cannot_add_lines_or_overrun_the_line_limit() -> Result<()> {
    let subject = format!("a\r\nStatus: 2.0.0\r\n{}", "é".repeat(2_000));
    let notice = compose(&rejected(), Some(&subject))?;
    assert!(!notice.lines().any(|line| line.starts_with("Status: 2.0.0")));
    assert!(notice.lines().all(|line| line.len() <= 998));
    Ok(())
}
