use std::num::NonZeroU32;

use haku_core::message::Uid;
use secrecy::ExposeSecret;

use super::{
    AppendRequest, AppendResult, Authentication, Event, ExpungeRequest, ExpungeResult,
    FetchRequest, FlagUpdateMode, MailboxMutationResult, MailboxRead, MailboxSnapshot,
    MessageSummary, SearchCriteria, SearchRequest, SearchResult, Session, StoreRequest,
    StoreResult, StoredFlags, SubscribedMailbox, TransferRequest, TransferResult,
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
            | Event::ListSubscribedMailboxes
            | Event::ReadMailbox(_)
            | Event::RefreshMailbox(_)
            | Event::Fetch(_)
            | Event::CreateMailbox(_)
            | Event::DeleteMailbox(_)
            | Event::RenameMailbox { .. }
            | Event::SubscribeMailbox { .. }
            | Event::StoreFlags(_)
            | Event::CopyMessages(_)
            | Event::MoveMessages(_)
            | Event::ExpungeMailbox(_)
            | Event::AppendMessage(_)
            | Event::SearchMailbox(_)
            | Event::StartTls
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
        deleted: false,
        keywords: Vec::new(),
        envelope: None,
        body_structure: None,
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
        let content = target
            .needs_content
            .then(|| match target.message.uid.get() {
                2 => PLAIN,
                _ => MULTIPART,
            });
        let response = session.fetch_response(target, content);
        text.push_str(&String::from_utf8_lossy(&response.to_vec()));
    }
    session.fetch_finished(true, None);
    text.push_str(&drain(session));
    (request, text)
}

#[test]
fn greeting_and_capability_offer_plain_authentication() {
    let mut session = Session::new();
    assert_eq!(
        session.greeting(),
        b"* OK [CAPABILITY IMAP4rev1 AUTH=PLAIN IDLE MOVE] Haku IMAP ready\r\n"
    );
    assert_eq!(
        replies(&mut session, "a CAPABILITY\r\n"),
        "* CAPABILITY IMAP4rev1 AUTH=PLAIN IDLE MOVE\r\na OK CAPABILITY completed\r\n"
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
        "c OK [CAPABILITY IMAP4rev1 AUTH=PLAIN IDLE MOVE] Authenticated\r\n"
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

    let Event::ListSubscribedMailboxes = next(&mut session, "c LSUB \"\" inbox\r\n") else {
        panic!("expected a subscribed mailbox list");
    };
    let subscribed = [
        SubscribedMailbox {
            name: "INBOX".to_owned(),
            selectable: true,
        },
        SubscribedMailbox {
            name: "Archive/2026".to_owned(),
            selectable: false,
        },
    ];
    session.subscribed_mailboxes_listed(Some(&subscribed));
    assert_eq!(
        drain(&mut session),
        "* LSUB () \"/\" INBOX\r\nc OK LSUB completed\r\n"
    );

    next(&mut session, "c2 LSUB \"\" %\r\n");
    session.subscribed_mailboxes_listed(Some(&subscribed));
    assert_eq!(
        drain(&mut session),
        "* LSUB () \"/\" INBOX\r\n* LSUB (\\Noselect) \"/\" Archive\r\nc2 OK LSUB completed\r\n"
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
         * OK [PERMANENTFLAGS (\\Answered \\Flagged \\Deleted \\Seen \\Draft \\*)] Flags permitted\r\n\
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
    assert!(request.messages.iter().all(|target| !target.needs_content));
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
    assert!(request.messages.iter().all(|target| target.needs_content));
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
             BODY[TEXT] {{7}}\r\nHello\r\n BODY[]<0> {{4}}\r\nFrom RFC822.SIZE {} FLAGS (\\Seen))\r\n\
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
fn stored_metadata_fetch_matches_message_without_loading_content() {
    let mut baseline = selected();
    let (_, expected) = fetch(&mut baseline, "a FETCH 1:2 (ENVELOPE BODYSTRUCTURE)\r\n");
    let mut session = logged_in();
    next(&mut session, "s SELECT INBOX\r\n");
    let mut mailbox = snapshot();
    for (entry, content) in mailbox.messages.iter_mut().zip([PLAIN, MULTIPART]) {
        let haku_core::message::ImapMetadata {
            envelope,
            body_structure,
        } = super::message_metadata(content);
        entry.envelope = Some(envelope);
        entry.body_structure = Some(body_structure);
    }
    session.mailbox_read(MailboxRead::Found(mailbox));
    drain(&mut session);
    let (request, actual) = fetch(&mut session, "a FETCH 1:2 (ENVELOPE BODYSTRUCTURE)\r\n");
    assert!(request.messages.iter().all(|target| !target.needs_content));
    assert_eq!(actual, expected);
}

#[test]
fn mixed_metadata_fetch_reads_only_legacy_message() {
    let mut session = logged_in();
    next(&mut session, "s SELECT INBOX\r\n");
    let mut mailbox = snapshot();
    let haku_core::message::ImapMetadata {
        envelope,
        body_structure,
    } = super::message_metadata(PLAIN);
    mailbox.messages[0].envelope = Some(envelope);
    mailbox.messages[0].body_structure = Some(body_structure);
    session.mailbox_read(MailboxRead::Found(mailbox));
    drain(&mut session);
    let (request, _) = fetch(&mut session, "a FETCH 1:2 (ENVELOPE BODYSTRUCTURE)\r\n");
    assert!(!request.messages[0].needs_content);
    assert!(request.messages[1].needs_content);
}

#[test]
fn fetch_failure_is_reported_after_partial_responses() {
    let mut session = selected();
    let Event::Fetch(_) = next(&mut session, "a FETCH 1:2 BODY[]\r\n") else {
        panic!("expected a fetch");
    };
    session.fetch_finished(false, None);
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

#[test]
fn store_updates_flags_and_respects_silent_and_uid_mode() {
    let mut session = selected();
    let Event::StoreFlags(request) = next(
        &mut session,
        "a STORE 1 +FLAGS (\\Seen \\Flagged $Important)\r\n",
    ) else {
        panic!("expected store");
    };
    assert_eq!(
        request,
        StoreRequest {
            mailbox_id: "inbox-id".to_owned(),
            uids: vec![Uid::new(2).expect("uid")],
            mode: FlagUpdateMode::Add,
            deleted: false,
            keywords: vec![
                "$seen".to_owned(),
                "$flagged".to_owned(),
                "$Important".to_owned(),
            ],
        }
    );
    session.flags_stored(StoreResult::Completed {
        change_counter: 1,
        messages: vec![StoredFlags {
            uid: Uid::new(2).expect("uid"),
            deleted: false,
            keywords: vec![
                "$seen".to_owned(),
                "$flagged".to_owned(),
                "$Important".to_owned(),
            ],
        }],
    });
    assert_eq!(
        drain(&mut session),
        "* 1 FETCH (FLAGS (\\Flagged \\Seen $Important))\r\na OK STORE completed\r\n"
    );

    let Event::StoreFlags(silent) = next(
        &mut session,
        "b UID STORE 2,4 +FLAGS.SILENT (\\Deleted)\r\n",
    ) else {
        panic!("expected silent uid store");
    };
    assert!(silent.deleted);
    assert_eq!(silent.uids.len(), 2);
    session.flags_stored(StoreResult::Completed {
        change_counter: 2,
        messages: vec![
            StoredFlags {
                uid: Uid::new(2).expect("uid"),
                deleted: true,
                keywords: vec!["$seen".to_owned()],
            },
            StoredFlags {
                uid: Uid::new(4).expect("uid"),
                deleted: true,
                keywords: Vec::new(),
            },
        ],
    });
    assert_eq!(drain(&mut session), "b OK STORE completed\r\n");

    let Event::StoreFlags(_) = next(&mut session, "c UID STORE 4 -FLAGS (\\Deleted)\r\n") else {
        panic!("expected uid store");
    };
    session.flags_stored(StoreResult::Completed {
        change_counter: 3,
        messages: vec![StoredFlags {
            uid: Uid::new(4).expect("uid"),
            deleted: false,
            keywords: Vec::new(),
        }],
    });
    assert_eq!(
        drain(&mut session),
        "* 2 FETCH (UID 4 FLAGS ())\r\nc OK STORE completed\r\n"
    );
}

#[test]
fn copy_move_expunge_and_close_emit_rfc_responses() {
    let mut session = selected();
    let Event::CopyMessages(copy) = next(&mut session, "a COPY 1:2 Archive\r\n") else {
        panic!("expected copy");
    };
    assert_eq!(
        copy,
        TransferRequest {
            source_mailbox_id: "inbox-id".to_owned(),
            destination_name: "Archive".to_owned(),
            uids: vec![Uid::new(2).expect("uid"), Uid::new(4).expect("uid")],
        }
    );
    session.messages_copied(TransferResult::Completed {
        destination_uid_validity: NonZeroU32::new(9).expect("uidvalidity"),
        source_uids: vec![Uid::new(2).expect("uid"), Uid::new(4).expect("uid")],
        destination_uids: vec![Uid::new(10).expect("uid"), Uid::new(11).expect("uid")],
        change_counter: 1,
    });
    assert_eq!(
        drain(&mut session),
        "a OK [COPYUID 9 2,4 10:11] COPY completed\r\n"
    );

    let Event::MoveMessages(mv) = next(&mut session, "b UID MOVE 2 Trash\r\n") else {
        panic!("expected move");
    };
    assert_eq!(mv.destination_name, "Trash");
    session.messages_moved(TransferResult::Completed {
        destination_uid_validity: NonZeroU32::new(12).expect("uidvalidity"),
        source_uids: vec![Uid::new(2).expect("uid")],
        destination_uids: vec![Uid::new(1).expect("uid")],
        change_counter: 2,
    });
    assert_eq!(
        drain(&mut session),
        "* OK [COPYUID 12 2 1] Moved\r\n* 1 EXPUNGE\r\nb OK MOVE completed\r\n"
    );

    let Event::ExpungeMailbox(exp) = next(&mut session, "c EXPUNGE\r\n") else {
        panic!("expected expunge");
    };
    assert_eq!(
        exp,
        ExpungeRequest {
            mailbox_id: "inbox-id".to_owned(),
            uids: None,
        }
    );
    session.mailbox_expunged(ExpungeResult::Completed {
        change_counter: 3,
        expunged_uids: vec![Uid::new(4).expect("uid")],
    });
    assert_eq!(
        drain(&mut session),
        "* 1 EXPUNGE\r\nc OK EXPUNGE completed\r\n"
    );

    let Event::ExpungeMailbox(_) = next(&mut session, "d CLOSE\r\n") else {
        panic!("expected close expunge");
    };
    session.mailbox_expunged(ExpungeResult::Completed {
        change_counter: 4,
        expunged_uids: vec![],
    });
    assert_eq!(drain(&mut session), "d OK CLOSE completed\r\n");
    assert_eq!(
        replies(&mut session, "e EXPUNGE\r\n"),
        "e BAD No mailbox selected\r\n"
    );
}

#[test]
fn mailbox_management_commands() {
    let mut session = logged_in();
    let Event::CreateMailbox(name) = next(&mut session, "a CREATE Archive/2026\r\n") else {
        panic!("expected create");
    };
    assert_eq!(name, "Archive/2026");
    session.mailbox_mutated(MailboxMutationResult::Ok);
    assert_eq!(drain(&mut session), "a OK CREATE completed\r\n");

    let Event::RenameMailbox { from, to } = next(&mut session, "b RENAME Archive/2026 Old\r\n")
    else {
        panic!("expected rename");
    };
    assert_eq!((from.as_str(), to.as_str()), ("Archive/2026", "Old"));
    session.mailbox_mutated(MailboxMutationResult::Ok);
    assert_eq!(drain(&mut session), "b OK RENAME completed\r\n");

    let Event::SubscribeMailbox { name, subscribed } = next(&mut session, "c SUBSCRIBE Old\r\n")
    else {
        panic!("expected subscribe");
    };
    assert_eq!((name.as_str(), subscribed), ("Old", true));
    session.mailbox_mutated(MailboxMutationResult::Ok);
    assert_eq!(drain(&mut session), "c OK SUBSCRIBE completed\r\n");

    let Event::DeleteMailbox(name) = next(&mut session, "d DELETE Old\r\n") else {
        panic!("expected delete");
    };
    assert_eq!(name, "Old");
    session.mailbox_mutated(MailboxMutationResult::Ok);
    assert_eq!(drain(&mut session), "d OK DELETE completed\r\n");
}

#[test]
fn append_and_search_commands() {
    let mut session = logged_in();
    assert_eq!(
        replies(
            &mut session,
            "e APPEND INBOX (\\Seen) \"05-Dec-2026 10:00:00 +0000\" {12}\r\n"
        ),
        "+ Ready for literal data\r\n"
    );
    let Event::AppendMessage(append) = next(&mut session, "Subject: A\r\n\r\n") else {
        panic!("expected append");
    };
    assert_eq!(
        append,
        AppendRequest {
            mailbox_name: "INBOX".to_owned(),
            received_at: Some(1_796_464_800),
            deleted: false,
            keywords: vec!["$seen".to_owned()],
            message: b"Subject: A\r\n".to_vec(),
        }
    );
    session.message_appended(AppendResult::Appended {
        uid_validity: NonZeroU32::new(7).expect("uidvalidity"),
        uid: Uid::new(5).expect("uid"),
        change_counter: 5,
        size: 12,
        received_at: 1_796_464_800,
        deleted: false,
        keywords: vec!["$seen".to_owned()],
        imap_metadata: super::message_metadata(PLAIN),
    });
    assert_eq!(
        drain(&mut session),
        "e OK [APPENDUID 7 5] APPEND completed\r\n"
    );

    next(&mut session, "s SELECT INBOX\r\n");
    session.mailbox_read(MailboxRead::Found(snapshot()));
    drain(&mut session);

    let Event::SearchMailbox(search) = next(
        &mut session,
        "f UID SEARCH CHARSET UTF-8 FROM \"ana\" UNSEEN 1:2\r\n",
    ) else {
        panic!("expected search");
    };
    assert_eq!(
        search,
        SearchRequest {
            mailbox_id: "inbox-id".to_owned(),
            criteria: SearchCriteria::And(vec![
                SearchCriteria::Header {
                    name: "from".to_owned(),
                    value: "ana".to_owned(),
                },
                SearchCriteria::Keyword {
                    keyword: "$seen".to_owned(),
                    present: false,
                },
                SearchCriteria::UidRanges(vec![(2, 2), (4, 4)]),
            ]),
        }
    );
    session.mailbox_searched(SearchResult::Found(vec![Uid::new(4).expect("uid")]));
    assert_eq!(
        drain(&mut session),
        "* SEARCH 4\r\nf OK SEARCH completed\r\n"
    );

    assert_eq!(
        replies(&mut session, "g SEARCH CHARSET ISO-8859-1 ALL\r\n"),
        "g NO [BADCHARSET (US-ASCII UTF-8)] Unsupported charset\r\n"
    );
    assert_eq!(
        replies(&mut session, "h SEARCH BODY \"hello\"\r\n"),
        "h NO [CANNOT] Unsupported search criteria\r\n"
    );
}

#[test]
fn noop_refresh_emits_expunge_flag_updates_and_exists() {
    let mut session = selected();
    next(&mut session, "a NOOP\r\n");
    let mut refreshed = snapshot();
    refreshed.change_counter = 4;
    refreshed.messages.remove(0);
    refreshed.messages[0].keywords.push("$seen".to_owned());
    refreshed.messages.push(summary(6, 40));
    session.mailbox_refreshed(MailboxRead::Found(refreshed));
    assert_eq!(
        drain(&mut session),
        "* 1 EXPUNGE\r\n* 1 FETCH (FLAGS (\\Seen))\r\n* 2 EXISTS\r\na OK Completed\r\n"
    );
}

#[test]
fn copy_and_move_into_selected_mailbox_keep_snapshot_and_noop_consistent() {
    let mut session = selected();
    let Event::CopyMessages(_) = next(&mut session, "a COPY 1 INBOX\r\n") else {
        panic!("expected copy");
    };
    session.messages_copied(TransferResult::Completed {
        destination_uid_validity: NonZeroU32::new(1_700_000_000).expect("uidvalidity"),
        source_uids: vec![Uid::new(2).expect("uid")],
        destination_uids: vec![Uid::new(5).expect("uid")],
        change_counter: 1,
    });
    assert_eq!(
        drain(&mut session),
        "* 3 EXISTS\r\na OK [COPYUID 1700000000 2 5] COPY completed\r\n"
    );

    let (req, _) = fetch(&mut session, "b FETCH 3 (UID)\r\n");
    assert_eq!(req.messages[0].message.uid, Uid::new(5).expect("uid"));

    next(&mut session, "c NOOP\r\n");
    let mut after_copy = snapshot();
    after_copy.change_counter = 1;
    after_copy.uid_next = NonZeroU32::new(6).expect("uidnext");
    after_copy.messages.push(summary(5, PLAIN.len()));
    session.mailbox_refreshed(MailboxRead::Found(after_copy));
    assert_eq!(drain(&mut session), "c OK Completed\r\n");

    let Event::MoveMessages(_) = next(&mut session, "d UID MOVE 2 INBOX\r\n") else {
        panic!("expected move");
    };
    session.messages_moved(TransferResult::Completed {
        destination_uid_validity: NonZeroU32::new(1_700_000_000).expect("uidvalidity"),
        source_uids: vec![Uid::new(2).expect("uid")],
        destination_uids: vec![Uid::new(6).expect("uid")],
        change_counter: 2,
    });
    assert_eq!(
        drain(&mut session),
        "* OK [COPYUID 1700000000 2 6] Moved\r\n* 1 EXPUNGE\r\n* 3 EXISTS\r\nd OK MOVE completed\r\n"
    );

    let (req, _) = fetch(&mut session, "e FETCH 3 (UID)\r\n");
    assert_eq!(req.messages[0].message.uid, Uid::new(6).expect("uid"));

    next(&mut session, "f NOOP\r\n");
    let after_move = MailboxSnapshot {
        id: "inbox-id".to_owned(),
        uid_validity: NonZeroU32::new(1_700_000_000).expect("uidvalidity"),
        uid_next: NonZeroU32::new(7).expect("uidnext"),
        change_counter: 2,
        messages: vec![
            summary(4, MULTIPART.len()),
            summary(5, PLAIN.len()),
            summary(6, PLAIN.len()),
        ],
    };
    session.mailbox_refreshed(MailboxRead::Found(after_move));
    assert_eq!(drain(&mut session), "f OK Completed\r\n");
}

#[test]
fn non_peek_fetch_updates_selected_change_counter() {
    let mut session = selected();
    let Event::Fetch(request) = next(&mut session, "a FETCH 1 BODY[]\r\n") else {
        panic!("expected fetch");
    };
    assert_eq!(request.mark_seen_uids, [Uid::new(2).expect("uid")]);
    session.fetch_finished(true, Some(9));
    drain(&mut session);
    replies(&mut session, "b IDLE\r\n");
    assert_eq!(session.idle_mailbox(), Some(("INBOX", 9)));
}
