//! Shared validation and preparation for outbound Messages.

use haku_core::{email_address::EmailAddress, submission::SubmissionRejection};
use haku_protocol::submission::prepare_submission;

fn mail_account() -> EmailAddress {
    "sender@example.test".parse().expect("valid address")
}

#[test]
fn preparation_removes_all_top_level_bcc_and_keeps_body_bytes() {
    let source = b"From: Sender <sender@EXAMPLE.test>\r\n\
        bCC: folded@example.test,\r\n\
        \tother@example.test\r\n\
        Subject: synthetic\r\n\
        Bcc: last@example.test\r\n\r\n\
        Bcc: part of the body\r\n\xff";
    let prepared = prepare_submission(&mail_account(), source, b"").expect("valid Submission");
    assert_eq!(
        prepared.bytes,
        b"From: Sender <sender@EXAMPLE.test>\r\nSubject: synthetic\r\n\r\nBcc: part of the body\r\n\xff\r\n"
    );
    assert!(prepared.has_8bit_body);
}

#[test]
fn preparation_rejects_missing_ambiguous_or_mismatched_from() {
    for source in [
        &b"Subject: hi\r\n\r\nHi\r\n"[..],
        &b"From: sender@example.test\r\nFrom: sender@example.test\r\n\r\n"[..],
        &b"From: sender@example.test, other@example.test\r\n\r\n"[..],
        &b"From: Sender@example.test\r\n\r\n"[..],
    ] {
        assert!(matches!(
            prepare_submission(&mail_account(), source, b""),
            Err(SubmissionRejection::ForbiddenFrom)
        ));
    }
}
