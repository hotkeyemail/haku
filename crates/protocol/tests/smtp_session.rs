//! Drive the inbound SMTP session through the events its host sees.

use haku_core::email_address::EmailAddress;
use haku_protocol::smtp::{
    Event, RecipientStatus, Session, SessionConfig, TransmissionProtocol, received_header,
};

const LIMIT: u64 = 64;

fn session() -> Session {
    Session::new(SessionConfig {
        hostname: "mx.example.test".to_owned(),
        max_message_size: LIMIT,
    })
}

/// Feeds input and collects events until the session needs more input or an answer.
fn feed(session: &mut Session, input: &str) -> Vec<Event> {
    session.receive(input.as_bytes());
    std::iter::from_fn(|| session.next_event()).collect()
}

fn replies(events: &[Event]) -> Vec<String> {
    events
        .iter()
        .filter_map(|event| match event {
            Event::Reply(reply) => Some(String::from_utf8_lossy(reply).into_owned()),
            Event::Authenticate(_)
            | Event::CheckRecipient(_)
            | Event::MessageStarted { .. }
            | Event::MessageData(_)
            | Event::MessageEnded
            | Event::MessageAborted
            | Event::SubmissionRefused(_)
            | Event::StartTls
            | Event::Close => None,
        })
        .collect()
}

fn code(reply: &str) -> &str {
    &reply[..3]
}

fn address(text: &str) -> EmailAddress {
    text.parse().expect("test addresses are valid")
}

/// Runs a session up to an accepted recipient and the DATA command.
fn open_transaction(session: &mut Session) {
    assert_eq!(code(&session.greeting()), "220");
    feed(
        session,
        "EHLO client.example\r\nMAIL FROM:<sender@outside.example>\r\n",
    );
    let events = feed(session, "RCPT TO:<mail@example.test>\r\n");
    assert_eq!(
        events,
        [Event::CheckRecipient(address("mail@example.test"))]
    );
    session.recipient_checked(RecipientStatus::Accepted);
    assert_eq!(code(&replies(&feed(session, ""))[0]), "250");
    let events = feed(session, "DATA\r\n");
    assert_eq!(code(&replies(&events)[0]), "354");
    assert!(events.contains(&Event::MessageStarted {
        helo: "client.example".to_owned(),
        mail_from: "sender@outside.example".to_owned(),
        recipients: vec![address("mail@example.test")],
        protocol: TransmissionProtocol::Esmtp,
    }));
}

fn message_data(events: &[Event]) -> Vec<u8> {
    events
        .iter()
        .filter_map(|event| match event {
            Event::MessageData(data) => Some(data.as_slice()),
            Event::Reply(_)
            | Event::Authenticate(_)
            | Event::CheckRecipient(_)
            | Event::MessageStarted { .. }
            | Event::MessageEnded
            | Event::MessageAborted
            | Event::SubmissionRefused(_)
            | Event::StartTls
            | Event::Close => None,
        })
        .flatten()
        .copied()
        .collect()
}

#[test]
fn ehlo_advertises_the_size_limit() {
    let mut session = session();
    let reply = replies(&feed(&mut session, "EHLO client.example\r\n")).concat();
    assert!(reply.starts_with("250-mx.example.test"), "{reply}");
    assert!(reply.contains(&format!("SIZE {LIMIT}\r\n")), "{reply}");
}

#[test]
fn message_is_acknowledged_only_after_it_is_stored() {
    let mut session = session();
    open_transaction(&mut session);
    let events = feed(&mut session, "Subject: hi\r\n\r\nbody\r\n.\r\n");
    assert_eq!(message_data(&events), b"Subject: hi\r\n\r\nbody\r\n");
    assert_eq!(events.last(), Some(&Event::MessageEnded));
    assert_eq!(replies(&events), Vec::<String>::new());
    assert_eq!(session.next_event(), None);

    session.message_stored(true);
    assert_eq!(code(&replies(&feed(&mut session, ""))[0]), "250");
}

#[test]
fn storage_failure_is_a_temporary_error() {
    let mut session = session();
    open_transaction(&mut session);
    feed(&mut session, "x\r\n.\r\n");
    session.message_stored(false);
    assert_eq!(code(&replies(&feed(&mut session, ""))[0]), "451");
}

#[test]
fn leading_dot_is_unstuffed_on_the_first_line() {
    let mut session = session();
    open_transaction(&mut session);
    let events = feed(&mut session, "..x\r\n.\r\n");
    assert_eq!(message_data(&events), b".x\r\n");

    let mut session = self::session();
    open_transaction(&mut session);
    let events = feed(&mut session, ".\r\n");
    assert_eq!(message_data(&events), b"");
    assert_eq!(events.last(), Some(&Event::MessageEnded));
}

#[test]
fn commands_after_the_data_wait_for_the_storage_answer() {
    let mut session = session();
    open_transaction(&mut session);
    let events = feed(&mut session, "x\r\n.\r\nQUIT\r\n");
    assert_eq!(events.last(), Some(&Event::MessageEnded));
    session.message_stored(true);
    let events = feed(&mut session, "");
    let replies = replies(&events);
    assert_eq!(
        replies.iter().map(|reply| code(reply)).collect::<Vec<_>>(),
        ["250", "221"]
    );
    assert_eq!(events.last(), Some(&Event::Close));
}

#[test]
fn oversized_message_is_aborted_and_rejected() {
    let mut session = session();
    open_transaction(&mut session);
    let body = "x".repeat(usize::try_from(LIMIT).expect("small limit") + 1);
    let events = feed(&mut session, &format!("{body}\r\n"));
    assert!(events.contains(&Event::MessageAborted));
    let events = feed(&mut session, ".\r\n");
    assert_eq!(code(&replies(&events)[0]), "552");
    assert!(!events.contains(&Event::MessageEnded));
}

#[test]
fn declared_size_over_the_limit_is_rejected_at_mail_from() {
    let mut session = session();
    feed(&mut session, "EHLO client.example\r\n");
    let events = feed(
        &mut session,
        &format!("MAIL FROM:<sender@outside.example> SIZE={}\r\n", LIMIT + 1),
    );
    assert_eq!(code(&replies(&events)[0]), "552");
}

#[test]
fn unknown_and_foreign_recipients_are_rejected() {
    for (status, expected) in [
        (RecipientStatus::UnknownMailAccount, "550"),
        (RecipientStatus::RelayDenied, "550"),
        (RecipientStatus::Unavailable, "451"),
    ] {
        let mut session = session();
        feed(&mut session, "EHLO client.example\r\nMAIL FROM:<>\r\n");
        let events = feed(&mut session, "RCPT TO:<someone@elsewhere.example>\r\n");
        assert_eq!(
            events,
            [Event::CheckRecipient(address("someone@elsewhere.example"))]
        );
        session.recipient_checked(status);
        assert_eq!(code(&replies(&feed(&mut session, ""))[0]), expected);
        let events = feed(&mut session, "DATA\r\n");
        assert_eq!(code(&replies(&events)[0]), "554", "no valid recipients");
    }
}

#[test]
fn bare_line_feed_in_a_command_is_rejected() {
    let mut session = session();
    let events = feed(&mut session, "EHLO client.example\n");
    assert_eq!(code(&replies(&events)[0]), "500");
    let events = feed(&mut session, "NOOP\r\n");
    assert_eq!(code(&replies(&events)[0]), "250");
}

#[test]
fn recipient_needs_a_transaction() {
    let mut session = session();
    let events = feed(
        &mut session,
        "EHLO client.example\r\nRCPT TO:<mail@example.test>\r\n",
    );
    assert_eq!(code(&replies(&events)[1]), "503");
}

#[test]
fn quit_closes_the_session() {
    let mut session = session();
    let events = feed(&mut session, "QUIT\r\n");
    assert_eq!(code(&replies(&events)[0]), "221");
    assert_eq!(events.last(), Some(&Event::Close));
}

#[test]
fn ehlo_offers_starttls_until_tls_is_started() {
    let mut session = session();
    let events = feed(&mut session, "EHLO client.example\r\n");
    assert!(replies(&events)[0].contains("250-STARTTLS\r\n"));
    let events = feed(&mut session, "STARTTLS\r\n");
    assert_eq!(code(&replies(&events)[0]), "220");
    assert_eq!(events.last(), Some(&Event::StartTls));
    session.tls_started();
    let events = feed(&mut session, "EHLO client.example\r\n");
    assert!(!replies(&events)[0].contains("STARTTLS"));
    let events = feed(&mut session, "STARTTLS\r\n");
    assert_eq!(code(&replies(&events)[0]), "503");
}

#[test]
fn starttls_forgets_the_greeting_and_any_pipelined_input() {
    let mut session = session();
    let events = feed(
        &mut session,
        "EHLO client.example\r\nMAIL FROM:<a@outside.example>\r\nSTARTTLS\r\nMAIL FROM:<injected@outside.example>\r\n",
    );
    assert_eq!(events.last(), Some(&Event::StartTls));
    session.tls_started();
    assert_eq!(feed(&mut session, ""), []);
    let events = feed(&mut session, "MAIL FROM:<sender@outside.example>\r\n");
    assert_eq!(code(&replies(&events)[0]), "503");
}

#[test]
fn input_waits_while_tls_is_negotiated() {
    let mut session = session();
    feed(&mut session, "EHLO client.example\r\nSTARTTLS\r\n");
    assert_eq!(feed(&mut session, "NOOP\r\n"), []);
}

#[test]
fn starttls_takes_no_parameters_and_needs_a_greeting() {
    let mut session = session();
    let events = feed(&mut session, "STARTTLS\r\n");
    assert_eq!(code(&replies(&events)[0]), "503");
}

#[test]
fn session_reports_transmission_protocol_by_greeting_and_tls() {
    let check = |greeting: &str, use_tls: bool, expected: TransmissionProtocol| {
        let mut session = session();
        if use_tls {
            feed(&mut session, "EHLO client.example\r\nSTARTTLS\r\n");
            session.tls_started();
        }
        feed(&mut session, &format!("{greeting}\r\nMAIL FROM:<>\r\n"));
        feed(&mut session, "RCPT TO:<mail@example.test>\r\n");
        session.recipient_checked(RecipientStatus::Accepted);
        let events = feed(&mut session, "DATA\r\n");
        assert!(events.contains(&Event::MessageStarted {
            helo: "client.example".to_owned(),
            mail_from: String::new(),
            recipients: vec![address("mail@example.test")],
            protocol: expected,
        }));
    };
    check("HELO client.example", false, TransmissionProtocol::Smtp);
    check("HELO client.example", true, TransmissionProtocol::Smtps);
    check("EHLO client.example", false, TransmissionProtocol::Esmtp);
    check("EHLO client.example", true, TransmissionProtocol::Esmtps);
}

#[test]
fn received_header_formats_rfc_5321_trace_and_sanitizes_domains() {
    use std::net::{Ipv4Addr, Ipv6Addr};

    let v4 = received_header(
        "client.example",
        Ipv4Addr::new(192, 0, 2, 1).into(),
        "mx.example.test",
        TransmissionProtocol::Esmtp,
        1_796_589_121,
    );
    assert_eq!(
        v4,
        "Received: from client.example ([192.0.2.1]) by mx.example.test with ESMTP; Sun, 6 Dec 2026 20:32:01 +0000\r\n"
    );

    let v6 = received_header(
        "[IPv6:2001:db8::1]",
        Ipv6Addr::new(0x2001, 0x0db8, 0, 0, 0, 0, 0, 1).into(),
        "mx.example.test",
        TransmissionProtocol::Esmtps,
        0,
    );
    assert_eq!(
        v6,
        "Received: from [IPv6:2001:db8::1] ([IPv6:2001:db8::1]) by mx.example.test with ESMTPS; Thu, 1 Jan 1970 00:00:00 +0000\r\n"
    );

    let mapped_v4 = received_header(
        "evil;foo\r\nX-Injected: 1",
        Ipv6Addr::new(0, 0, 0, 0, 0, 0xffff, 0xc000, 0x0201).into(),
        "",
        TransmissionProtocol::Smtp,
        0,
    );
    assert_eq!(
        mapped_v4,
        "Received: from evilfooX-Injected:1 ([192.0.2.1]) by unknown with SMTP; Thu, 1 Jan 1970 00:00:00 +0000\r\n"
    );
}
