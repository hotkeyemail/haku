use std::num::NonZeroU32;

use haku_core::message::Uid;
use secrecy::ExposeSecret;

use super::{
    Authentication, Event, FetchRequest, MailboxRead, MailboxSnapshot, MessageSummary, Session,
};

const PLAIN: &[u8] = b"From: Ana <ana@outside.example>\r\nTo: seed@example.test\r\n\
Subject: Hello\r\nDate: Fri, 4 Dec 2026 10:00:00 +0000\r\nMessage-ID: <1@outside.example>\r\n\r\nHello\r\n";

const MULTIPART: &[u8] = b"From: ana@outside.example\r\nSubject: Files\r\nMIME-Version: 1.0\r\n\
Content-Type: multipart/mixed; boundary=\"b\"\r\n\r\n--b\r\nContent-Type: text/plain; charset=utf-8\r\n\r\n\
Body text\r\n--b\r\nContent-Type: application/pdf\r\nContent-Disposition: attachment; filename=\"a.pdf\"\r\n\
Content-Transfer-Encoding: base64\r\n\r\nAAAA\r\n--b--\r\n";

fn drain(session: &mut Session) -> String {
    let mut text = String::new();
    while let Some(event) = session.next_event() {
        match event {
            Event::Reply(bytes) => text.push_str(&String::from_utf8_lossy(&bytes)),
            other @ (Event::Authenticate(_)
            | Event::ListMailboxes
            | Event::ReadMailbox(_)
            | Event::RefreshMailbox(_)
            | Event::Fetch(_)
            | Event::Close) => panic!("unexpected event {other:?}"),
        }
    }
    text
}

fn replies(session: &mut Session, input: &str) -> String {
    session.receive(input.as_bytes());
    drain(session)
}

fn next(session: &mut Session, input: &str) -> Event {
    session.receive(input.as_bytes());
    session.next_event().expect("an event")
}

fn summary(uid: u32, size: usize) -> MessageSummary {
    MessageSummary {
        uid: Uid::new(uid).expect("UID"),
        size: u64::try_from(size).expect("size"),
        received_at: 1_796_464_800,
    }
}

fn snapshot() -> MailboxSnapshot {
    MailboxSnapshot {
        id: "inbox-id".to_owned(),
        uid_validity: NonZeroU32::new(1_700_000_000).expect("UIDVALIDITY"),
        uid_next: NonZeroU32::new(5).expect("UIDNEXT"),
        change_counter: 0,
        messages: vec![summary(2, PLAIN.len()), summary(4, MULTIPART.len())],
    }
}

fn logged_in() -> Session {
    let mut session = Session::new();
    let Event::Authenticate(_) = next(&mut session, "a LOGIN seed@example.test secret\r\n") else {
        panic!("expected authentication");
    };
    session.authenticated(Authentication::Accepted);
    drain(&mut session);
    session
}

fn selected() -> Session {
    let mut session = logged_in();
    let Event::ReadMailbox(_) = next(&mut session, "s SELECT INBOX\r\n") else {
        panic!("expected a mailbox read");
    };
    session.mailbox_read(MailboxRead::Found(snapshot()));
    drain(&mut session);
    session
}

/// Answers a fetch with the test messages and returns everything written.
fn fetch(session: &mut Session, command: &str) -> (FetchRequest, String) {
    let Event::Fetch(request) = next(session, command) else {
        panic!("expected a fetch");
    };
    let mut text = String::new();
    for target in &request.messages {
        let content = request
            .needs_content
            .then(|| match target.message.uid.get() {
                2 => PLAIN,
                _ => MULTIPART,
            });
        let response = session.fetch_response(target, content);
        text.push_str(&String::from_utf8_lossy(&response.to_vec()));
    }
    session.fetch_finished(true);
    text.push_str(&drain(session));
    (request, text)
}

#[test]
fn greeting_and_capability_offer_plain_authentication() {
    let mut session = Session::new();
    assert_eq!(
        session.greeting(),
        b"* OK [CAPABILITY IMAP4rev1 AUTH=PLAIN IDLE] Haku IMAP ready\r\n"
    );
    assert_eq!(
        replies(&mut session, "a CAPABILITY\r\n"),
        "* CAPABILITY IMAP4rev1 AUTH=PLAIN IDLE\r\na OK CAPABILITY completed\r\n"
    );
}

#[test]
fn login_asks_the_host_and_reports_the_outcome() {
    let mut session = Session::new();
    let Event::Authenticate(credentials) = next(
        &mut session,
        "a LOGIN \"seed@example.test\" \"pass word\"\r\n",
    ) else {
        panic!("expected authentication");
    };
    assert_eq!(credentials.username, "seed@example.test");
    assert_eq!(credentials.password.expose_secret(), "pass word");
    assert!(!format!("{credentials:?}").contains("pass word"));
    assert!(session.next_event().is_none());
    session.authenticated(Authentication::Rejected);
    assert_eq!(
        drain(&mut session),
        "a NO [AUTHENTICATIONFAILED] Invalid credentials\r\n"
    );

    next(&mut session, "b LOGIN seed@example.test secret\r\n");
    session.authenticated(Authentication::Unavailable);
    assert!(drain(&mut session).starts_with("b NO [UNAVAILABLE]"));

    next(&mut session, "c LOGIN seed@example.test secret\r\n");
    session.authenticated(Authentication::Accepted);
    assert_eq!(
        drain(&mut session),
        "c OK [CAPABILITY IMAP4rev1 AUTH=PLAIN IDLE] Authenticated\r\n"
    );
    assert_eq!(
        replies(&mut session, "d LOGIN x y\r\n"),
        "d BAD Already authenticated\r\n"
    );
}

#[test]
fn login_accepts_a_synchronizing_literal_password() {
    let mut session = Session::new();
    assert_eq!(
        replies(&mut session, "a LOGIN seed@example.test {6}\r\n"),
        "+ Ready for literal data\r\n"
    );
    let Event::Authenticate(credentials) = next(&mut session, "se cre\r\n") else {
        panic!("expected authentication");
    };
    assert_eq!(credentials.password.expose_secret(), "se cre");
}

#[test]
fn oversized_literal_is_refused_without_losing_the_connection() {
    let mut session = Session::new();
    assert_eq!(
        replies(&mut session, "a LOGIN seed {99999999}\r\n"),
        "a BAD Literal too large\r\n"
    );
    assert_eq!(replies(&mut session, "b NOOP\r\n"), "b OK Completed\r\n");
}

#[test]
fn authenticate_plain_with_continuation_and_initial_response() {
    let mut session = Session::new();
    assert_eq!(replies(&mut session, "a AUTHENTICATE PLAIN\r\n"), "+ \r\n");
    // "\0seed@example.test\0secret"
    let Event::Authenticate(credentials) =
        next(&mut session, "AHNlZWRAZXhhbXBsZS50ZXN0AHNlY3JldA==\r\n")
    else {
        panic!("expected authentication");
    };
    assert_eq!(credentials.username, "seed@example.test");
    assert_eq!(credentials.password.expose_secret(), "secret");
    session.authenticated(Authentication::Rejected);
    drain(&mut session);

    let Event::Authenticate(credentials) = next(
        &mut session,
        "b AUTHENTICATE PLAIN AHNlZWRAZXhhbXBsZS50ZXN0AHNlY3JldA==\r\n",
    ) else {
        panic!("expected authentication");
    };
    assert_eq!(credentials.username, "seed@example.test");
}

#[test]
fn authenticate_refuses_other_identities_and_mechanisms() {
    let mut session = Session::new();
    // "other\0seed@example.test\0secret"
    assert_eq!(
        replies(
            &mut session,
            "a AUTHENTICATE PLAIN b3RoZXIAc2VlZEBleGFtcGxlLnRlc3QAc2VjcmV0\r\n"
        ),
        "a NO [AUTHORIZATIONFAILED] Cannot act as another mail account\r\n"
    );
    assert_eq!(
        replies(&mut session, "b AUTHENTICATE CRAM-MD5\r\n"),
        "b NO Unsupported authentication mechanism\r\n"
    );
    assert_eq!(replies(&mut session, "c AUTHENTICATE PLAIN\r\n"), "+ \r\n");
    assert_eq!(
        replies(&mut session, "*\r\n"),
        "c BAD Authentication cancelled\r\n"
    );
}

#[test]
fn mailbox_commands_need_authentication() {
    let mut session = Session::new();
    assert_eq!(
        replies(&mut session, "a SELECT INBOX\r\n"),
        "a BAD Command not valid before authentication\r\n"
    );
    assert_eq!(
        replies(&mut session, "b garbage\r\n"),
        "b BAD Invalid command\r\n"
    );
}

#[test]
fn list_filters_the_mail_account_mailboxes() {
    let mut session = logged_in();
    let Event::ListMailboxes = next(&mut session, "a LIST \"\" \"*\"\r\n") else {
        panic!("expected a mailbox list");
    };
    let names = ["INBOX".to_owned(), "Archive/2026".to_owned()];
    session.mailboxes_listed(Some(&names));
    assert_eq!(
        drain(&mut session),
        "* LIST () \"/\" INBOX\r\n* LIST () \"/\" Archive/2026\r\na OK LIST completed\r\n"
    );

    next(&mut session, "b LIST \"\" %\r\n");
    session.mailboxes_listed(Some(&names));
    assert_eq!(
        drain(&mut session),
        "* LIST () \"/\" INBOX\r\nb OK LIST completed\r\n"
    );

    next(&mut session, "c LSUB \"\" inbox\r\n");
    session.mailboxes_listed(Some(&names));
    assert_eq!(
        drain(&mut session),
        "* LSUB () \"/\" INBOX\r\nc OK LSUB completed\r\n"
    );

    assert_eq!(
        replies(&mut session, "d LIST \"\" \"\"\r\n"),
        "* LIST (\\Noselect) \"/\" \"\"\r\nd OK LIST completed\r\n"
    );

    next(&mut session, "e LIST \"\" *\r\n");
    session.mailboxes_listed(None);
    assert!(drain(&mut session).starts_with("e NO [UNAVAILABLE]"));
}

#[test]
fn select_reports_the_snapshot() {
    let mut session = logged_in();
    let Event::ReadMailbox(name) = next(&mut session, "a SELECT inbox\r\n") else {
        panic!("expected a mailbox read");
    };
    assert_eq!(name, "INBOX");
    session.mailbox_read(MailboxRead::Found(snapshot()));
    assert_eq!(
        drain(&mut session),
        "* FLAGS (\\Answered \\Flagged \\Deleted \\Seen \\Draft)\r\n\
         * 2 EXISTS\r\n\
         * 0 RECENT\r\n\
         * OK [UNSEEN 1] First unseen message\r\n\
         * OK [PERMANENTFLAGS ()] Flags are not stored yet\r\n\
         * OK [UIDVALIDITY 1700000000] UIDs valid\r\n\
         * OK [UIDNEXT 5] Predicted next UID\r\n\
         a OK [READ-WRITE] SELECT completed\r\n"
    );

    next(&mut session, "b EXAMINE INBOX\r\n");
    session.mailbox_read(MailboxRead::Found(snapshot()));
    assert!(drain(&mut session).ends_with("b OK [READ-ONLY] EXAMINE completed\r\n"));

    next(&mut session, "c SELECT Missing\r\n");
    session.mailbox_read(MailboxRead::NotFound);
    assert_eq!(
        drain(&mut session),
        "c NO [NONEXISTENT] No such mailbox\r\n"
    );
    assert_eq!(
        replies(&mut session, "d FETCH 1 UID\r\n"),
        "d BAD No mailbox selected\r\n"
    );
}

#[test]
fn status_reports_counts_without_selecting() {
    let mut session = logged_in();
    next(
        &mut session,
        "a STATUS INBOX (MESSAGES RECENT UIDNEXT UIDVALIDITY UNSEEN)\r\n",
    );
    session.mailbox_read(MailboxRead::Found(snapshot()));
    assert_eq!(
        drain(&mut session),
        "* STATUS INBOX (MESSAGES 2 RECENT 0 UIDNEXT 5 UIDVALIDITY 1700000000 UNSEEN 2)\r\n\
         a OK STATUS completed\r\n"
    );
    assert_eq!(
        replies(&mut session, "b FETCH 1 UID\r\n"),
        "b BAD No mailbox selected\r\n"
    );
}

#[test]
fn fetch_of_metadata_needs_no_content() {
    let mut session = selected();
    let (request, text) = fetch(
        &mut session,
        "a FETCH 1:* (UID FLAGS RFC822.SIZE INTERNALDATE)\r\n",
    );
    assert_eq!(request.mailbox_id, "inbox-id");
    assert!(!request.needs_content);
    assert_eq!(
        text,
        format!(
            "* 1 FETCH (UID 2 FLAGS () RFC822.SIZE {} INTERNALDATE \"05-Dec-2026 10:00:00 +0000\")\r\n\
             * 2 FETCH (UID 4 FLAGS () RFC822.SIZE {} INTERNALDATE \"05-Dec-2026 10:00:00 +0000\")\r\n\
             a OK FETCH completed\r\n",
            PLAIN.len(),
            MULTIPART.len()
        )
    );
}

#[test]
fn uid_fetch_names_messages_by_uid_and_reports_the_uid() {
    let mut session = selected();
    let (request, text) = fetch(&mut session, "a UID FETCH 3:* BODY.PEEK[]\r\n");
    assert!(request.needs_content);
    assert_eq!(request.messages.len(), 1);
    let multipart = String::from_utf8_lossy(MULTIPART);
    assert_eq!(
        text,
        format!(
            "* 2 FETCH (UID 4 BODY[] {{{}}}\r\n{multipart})\r\na OK FETCH completed\r\n",
            MULTIPART.len()
        )
    );
}

#[test]
fn uid_fetch_resolves_a_wide_range_against_sparse_messages() {
    let mut session = logged_in();
    next(&mut session, "s SELECT INBOX\r\n");
    session.mailbox_read(MailboxRead::Found(MailboxSnapshot {
        messages: vec![summary(2, 0), summary(4_000_000_000, 0)],
        uid_next: NonZeroU32::new(4_000_000_001).expect("UIDNEXT"),
        change_counter: 0,
        ..snapshot()
    }));
    drain(&mut session);

    let (_, text) = fetch(&mut session, "a UID FETCH *:1,2 UID\r\n");
    assert_eq!(
        text,
        "* 1 FETCH (UID 2)\r\n* 2 FETCH (UID 4000000000)\r\na OK FETCH completed\r\n"
    );
}

#[test]
fn fetch_of_an_empty_set_completes_at_once() {
    let mut session = selected();
    assert_eq!(
        replies(&mut session, "a UID FETCH 7:9 UID\r\n"),
        "a OK FETCH completed\r\n"
    );
}

#[test]
fn fetch_sections_of_the_message() {
    let mut session = selected();
    let (_, text) = fetch(
        &mut session,
        "a FETCH 1 (BODY.PEEK[HEADER.FIELDS (SUBJECT FROM)] BODY[TEXT] BODY[]<0.4> RFC822.SIZE)\r\n",
    );
    assert_eq!(
        text,
        format!(
            "* 1 FETCH (BODY[HEADER.FIELDS (SUBJECT FROM)] {{51}}\r\n\
             From: Ana <ana@outside.example>\r\nSubject: Hello\r\n\r\n \
             BODY[TEXT] {{7}}\r\nHello\r\n BODY[]<0> {{4}}\r\nFrom RFC822.SIZE {})\r\n\
             a OK FETCH completed\r\n",
            PLAIN.len()
        )
    );

    let (_, text) = fetch(
        &mut session,
        "b FETCH 2 (BODY[1] BODY[2.MIME] RFC822.HEADER)\r\n",
    );
    assert!(
        text.starts_with("* 2 FETCH (BODY[1] {9}\r\nBody text BODY[2.MIME] {"),
        "{text}"
    );
    assert!(
        text.contains("Content-Transfer-Encoding: base64\r\n\r\n RFC822.HEADER {"),
        "{text}"
    );
}

#[test]
fn fetch_envelope_and_body_structure() {
    let mut session = selected();
    let (_, text) = fetch(&mut session, "a FETCH 1 (ENVELOPE)\r\n");
    assert_eq!(
        text,
        "* 1 FETCH (ENVELOPE (\"Fri, 4 Dec 2026 10:00:00 +0000\" \"Hello\" \
         ((\"Ana\" NIL \"ana\" \"outside.example\")) ((\"Ana\" NIL \"ana\" \"outside.example\")) \
         ((\"Ana\" NIL \"ana\" \"outside.example\")) ((NIL NIL \"seed\" \"example.test\")) \
         NIL NIL NIL \"<1@outside.example>\"))\r\na OK FETCH completed\r\n"
    );

    let (_, text) = fetch(&mut session, "b FETCH 2 (BODYSTRUCTURE)\r\n");
    assert_eq!(
        text,
        "* 2 FETCH (BODYSTRUCTURE ((\"TEXT\" \"PLAIN\" (\"charset\" \"utf-8\") NIL NIL \"7bit\" 9 0 NIL NIL)\
         (\"APPLICATION\" \"PDF\" NIL NIL NIL \"base64\" 4 NIL (\"attachment\" (\"filename\" \"a.pdf\"))) \
         \"MIXED\" (\"boundary\" \"b\") NIL))\r\nb OK FETCH completed\r\n"
    );
}

#[test]
fn fetch_failure_is_reported_after_partial_responses() {
    let mut session = selected();
    let Event::Fetch(_) = next(&mut session, "a FETCH 1:2 BODY[]\r\n") else {
        panic!("expected a fetch");
    };
    session.fetch_finished(false);
    assert!(drain(&mut session).starts_with("a NO [UNAVAILABLE]"));
    assert!(
        matches!(next(&mut session, "b NOOP\r\n"), Event::RefreshMailbox(name) if name == "INBOX")
    );
    session.mailbox_refreshed(MailboxRead::Found(snapshot()));
    assert_eq!(drain(&mut session), "b OK Completed\r\n");
}

#[test]
fn large_message_is_borrowed_not_copied() {
    let mut body = b"Subject: Large\r\n\r\n".to_vec();
    body.resize(10 * 1024 * 1024, b'x');
    let mut session = logged_in();
    next(&mut session, "s SELECT INBOX\r\n");
    session.mailbox_read(MailboxRead::Found(MailboxSnapshot {
        messages: vec![summary(1, body.len())],
        ..snapshot()
    }));
    drain(&mut session);
    let Event::Fetch(request) = next(
        &mut session,
        "a UID FETCH 1 (UID RFC822.SIZE BODY.PEEK[] BODY.PEEK[TEXT] BODY.PEEK[HEADER])\r\n",
    ) else {
        panic!("expected a fetch");
    };
    let response = session.fetch_response(&request.messages[0], Some(&body));
    // The response allocates only its framing, whatever the message size.
    assert!(response.owned_len() < 256, "{}", response.owned_len());
    assert!(response.to_vec().len() > 2 * body.len());
}

#[test]
fn logout_closes_the_connection() {
    let mut session = Session::new();
    session.receive(b"a LOGOUT\r\nb NOOP\r\n");
    let mut events = Vec::new();
    while let Some(event) = session.next_event() {
        events.push(event);
    }
    assert!(matches!(
        events.as_slice(),
        [Event::Reply(_), Event::Reply(_), Event::Close]
    ));
}
