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

#[test]
fn preparation_refuses_a_bare_cr_or_lf_anywhere_in_the_source() {
    for source in [
        // Bare LF in the body, the smuggling shape.
        &b"From: sender@example.test\r\n\r\nbody\n.\r\nMAIL FROM:<a@b.test>\r\n"[..],
        &b"From: sender@example.test\r\n\r\nbody\r.\r\n"[..],
        &b"From: sender@example.test\r\n\r\nbody\n"[..],
        &b"From: sender@example.test\r\n\r\nbody\r"[..],
        &b"From: sender@example.test\r\n\r\nbody\r\r\n"[..],
        &b"From: sender@example.test\r\n\r\nbody\n\r\n"[..],
        // Only the header block has the bare LF.
        &b"From: sender@example.test\nSubject: hi\r\n\r\nbody\r\n"[..],
        &b"From: sender@example.test\r\nSubject: hi\r\r\n\r\nbody\r\n"[..],
    ] {
        assert_eq!(
            prepare_submission(&mail_account(), source, b"").map(|_prepared| ()),
            Err(SubmissionRejection::BareLineEnding),
            "{}",
            String::from_utf8_lossy(source).escape_debug()
        );
    }
}

#[test]
fn a_bare_line_ending_is_refused_before_the_from_check() {
    assert_eq!(
        prepare_submission(&mail_account(), b"Subject: hi\n\nbody\n", b"").map(|_prepared| ()),
        Err(SubmissionRejection::BareLineEnding)
    );
}

#[test]
fn well_formed_line_endings_are_accepted() {
    for source in [
        &b"From: sender@example.test\r\n\r\nbody\r\n.\r\n"[..],
        &b"From: sender@example.test\r\n\r\n\r\n\r\n"[..],
        &b"From: sender@example.test\r\n\r\nno final crlf"[..],
    ] {
        assert!(prepare_submission(&mail_account(), source, b"").is_ok());
    }
}

#[test]
fn a_crlf_split_across_smtp_reads_is_valid_once_assembled() {
    use haku_protocol::smtp::{Event, Session, SessionConfig, SubmissionAuthentication};

    let mut session = Session::submission(
        SessionConfig {
            hostname: "mail.example.test".to_owned(),
            max_message_size: 1024,
        },
        true,
    );
    let mut data = Vec::new();
    // Every CRLF in the Message arrives split between two reads.
    for read in [
        "EHLO client.example\r\n",
        "AUTH PLAIN AHNlbmRlckBleGFtcGxlLnRlc3QAcGFzcw==\r\n",
        "MAIL FROM:<sender@example.test>\r\n",
        "RCPT TO:<a@outside.test>\r\n",
        "DATA\r\n",
        "From: sender@example.test\r",
        "\n\r",
        "\nbody\r",
        "\n.\r",
        "\n",
    ] {
        session.receive(read.as_bytes());
        while let Some(event) = session.next_event() {
            if let Event::MessageData(bytes) = event {
                data.extend_from_slice(&bytes);
            } else if matches!(event, Event::Authenticate(_)) {
                session
                    .submission_authenticated(SubmissionAuthentication::Accepted(mail_account()));
            }
        }
    }
    assert_eq!(data, b"From: sender@example.test\r\n\r\nbody\r\n");
    assert!(prepare_submission(&mail_account(), &data, b"").is_ok());
}
