//! SMTP submission behavior at the portable session boundary.

use haku_protocol::smtp::{
    Event, Session, SessionConfig, SubmissionAuthentication, TransmissionProtocol,
};

fn exchange(session: &mut Session, input: &str) -> Vec<Event> {
    session.receive(input.as_bytes());
    std::iter::from_fn(|| session.next_event()).collect()
}

fn reply(session: &mut Session, input: &str) -> String {
    let events = exchange(session, input);
    let [Event::Reply(reply)] = events.as_slice() else {
        panic!("expected one reply, got {events:?}");
    };
    String::from_utf8_lossy(reply).into_owned()
}

fn submission(implicit_tls: bool) -> Session {
    Session::submission(
        SessionConfig {
            hostname: "mail.example.test".to_owned(),
            max_message_size: 128,
        },
        implicit_tls,
    )
}

fn sign_in(session: &mut Session) {
    assert!(matches!(
        exchange(session, "AUTH PLAIN AG1haWxAZXhhbXBsZS50ZXN0AHBhc3M=\r\n").as_slice(),
        [Event::Authenticate(_)]
    ));
    session.submission_authenticated(SubmissionAuthentication::Accepted(
        "mail@example.test".parse().expect("valid address"),
    ));
    assert!(reply(session, "").starts_with("235 "));
}

#[test]
fn starttls_discards_plaintext_and_requires_a_new_ehlo_before_authentication() {
    let mut session = submission(false);
    let ehlo = reply(&mut session, "EHLO client.example\r\n");
    assert!(ehlo.contains("250-STARTTLS\r\n"));
    assert!(!ehlo.contains("AUTH"));
    assert!(reply(&mut session, "AUTH PLAIN secret\r\n").starts_with("530 "));
    assert!(matches!(
        exchange(&mut session, "STARTTLS\r\nEHLO injected.example\r\n").as_slice(),
        [Event::Reply(_), Event::StartTls]
    ));
    session.tls_started();
    assert!(reply(&mut session, "AUTH PLAIN secret\r\n").starts_with("503 "));
    let ehlo = reply(&mut session, "EHLO client.example\r\n");
    assert!(ehlo.contains("250-AUTH PLAIN\r\n"));
    assert!(!ehlo.contains("STARTTLS"));
    sign_in(&mut session);
}

#[test]
fn only_distinct_valid_recipients_count_toward_the_submission_limit() {
    let mut session = submission(true);
    assert!(reply(&mut session, "EHLO client.example\r\n").contains("AUTH PLAIN"));
    assert!(reply(&mut session, "MAIL FROM:<mail@example.test>\r\n").starts_with("530 "));
    sign_in(&mut session);
    assert!(reply(&mut session, "MAIL FROM:<Mail@example.test>\r\n").starts_with("550 "));
    assert!(reply(&mut session, "MAIL FROM:<mail@[192.0.2.1]>\r\n").starts_with("501 "));
    assert!(reply(&mut session, "MAIL FROM:<mail@EXAMPLE.TEST>\r\n").starts_with("250 "));
    assert!(reply(&mut session, "RCPT TO:<a@[192.0.2.1]>\r\n").starts_with("501 "));
    assert!(reply(&mut session, "DATA\r\n").starts_with("503 "));
    for index in 0..100 {
        let command = format!("RCPT TO:<a{index}@destination.test>\r\n");
        assert!(reply(&mut session, &command).starts_with("250 "));
    }
    assert!(reply(&mut session, "RCPT TO:<a0@DESTINATION.TEST>\r\n").starts_with("250 "));
    assert!(reply(&mut session, "RCPT TO:<A0@destination.test>\r\n").starts_with("452 "));
    let events = exchange(&mut session, "DATA\r\n");
    assert!(
        matches!(&events[..], [Event::Reply(_), Event::MessageStarted { recipients, .. }] if recipients.len() == 100)
    );
}

#[test]
fn authenticated_submission_reports_esmtpsa_for_the_received_trace() {
    let mut session = submission(true);
    reply(&mut session, "EHLO client.example\r\n");
    sign_in(&mut session);
    assert!(reply(&mut session, "MAIL FROM:<mail@example.test>\r\n").starts_with("250 "));
    assert!(reply(&mut session, "RCPT TO:<a@outside.test>\r\n").starts_with("250 "));
    let events = exchange(&mut session, "DATA\r\n");
    assert!(
        matches!(
            events.as_slice(),
            [
                Event::Reply(_),
                Event::MessageStarted {
                    protocol: TransmissionProtocol::Esmtpsa,
                    ..
                }
            ]
        ),
        "{events:?}"
    );
}

#[test]
fn data_waits_for_durable_acceptance_and_closes_on_unknown_commit() {
    use haku_core::submission::SubmissionOutcome;

    let mut session = submission(true);
    reply(&mut session, "EHLO client.example\r\n");
    sign_in(&mut session);
    for outcome in [
        SubmissionOutcome::Accepted(
            "01234567-89ab-cdef-0123-456789abcdef"
                .parse()
                .expect("valid Submission ID"),
        ),
        SubmissionOutcome::Unknown,
    ] {
        assert!(reply(&mut session, "MAIL FROM:<mail@example.test>\r\n").starts_with("250 "));
        assert!(reply(&mut session, "RCPT TO:<a@outside.test>\r\n").starts_with("250 "));
        exchange(&mut session, "DATA\r\n");
        assert!(matches!(
            exchange(&mut session, "test\r\n.\r\n").as_slice(),
            [Event::MessageData(_), Event::MessageEnded]
        ));
        assert_eq!(session.next_event(), None);
        session.submission_finished(outcome);
        match outcome {
            SubmissionOutcome::Accepted(_) => assert_eq!(
                reply(&mut session, ""),
                "250 2.0.0 OK queued as 01234567-89ab-cdef-0123-456789abcdef\r\n",
            ),
            SubmissionOutcome::Unknown => {
                assert_eq!(exchange(&mut session, "NOOP\r\n"), [Event::Close]);
            }
            SubmissionOutcome::Rejected(_) => {
                panic!("test only finishes queued and indeterminate DATA")
            }
        }
    }
}

#[test]
fn a_rolling_limit_refusal_is_a_temporary_failure_after_data() {
    use haku_core::submission::{SubmissionOutcome, SubmissionRejection};

    let mut session = submission(true);
    reply(&mut session, "EHLO client.example\r\n");
    sign_in(&mut session);
    assert!(reply(&mut session, "MAIL FROM:<mail@example.test>\r\n").starts_with("250 "));
    assert!(reply(&mut session, "RCPT TO:<a@outside.test>\r\n").starts_with("250 "));
    exchange(&mut session, "DATA\r\n");
    assert!(matches!(
        exchange(&mut session, "test\r\n.\r\n").as_slice(),
        [Event::MessageData(_), Event::MessageEnded]
    ));
    session.submission_finished(SubmissionOutcome::Rejected(SubmissionRejection::RateLimit));
    assert_eq!(
        reply(&mut session, ""),
        "451 4.7.0 Rolling sending limit reached\r\n"
    );
}

#[test]
fn a_bare_line_ending_refusal_is_permanent_after_data() {
    use haku_core::submission::{SubmissionOutcome, SubmissionRejection};

    let mut session = submission(true);
    reply(&mut session, "EHLO client.example\r\n");
    sign_in(&mut session);
    assert!(reply(&mut session, "MAIL FROM:<mail@example.test>\r\n").starts_with("250 "));
    assert!(reply(&mut session, "RCPT TO:<a@outside.test>\r\n").starts_with("250 "));
    exchange(&mut session, "DATA\r\n");
    assert!(matches!(
        exchange(&mut session, "test\n.\r\n.\r\n").as_slice(),
        [Event::MessageData(_), Event::MessageEnded]
    ));
    session.submission_finished(SubmissionOutcome::Rejected(
        SubmissionRejection::BareLineEnding,
    ));
    assert_eq!(
        reply(&mut session, ""),
        "550 5.6.0 Message contains a bare CR or LF\r\n"
    );
}

#[test]
fn size_is_checked_for_both_declared_and_undeclared_data() {
    let mut session = submission(true);
    reply(&mut session, "EHLO client.example\r\n");
    sign_in(&mut session);
    assert!(reply(&mut session, "MAIL FROM:<mail@example.test> SIZE=129\r\n").starts_with("552 "));
    assert!(reply(&mut session, "MAIL FROM:<mail@example.test>\r\n").starts_with("250 "));
    assert!(reply(&mut session, "RCPT TO:<a@outside.test>\r\n").starts_with("250 "));
    exchange(&mut session, "DATA\r\n");
    let source = format!("{}\r\n.\r\n", "x".repeat(129));
    assert!(matches!(
        exchange(&mut session, &source).as_slice(),
        [Event::MessageAborted, Event::Reply(reply)] if reply.starts_with(b"552 ")
    ));
}
