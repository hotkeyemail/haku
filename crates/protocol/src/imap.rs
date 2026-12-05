//! The `IMAP4rev1` session, as a state machine that does no I/O.
//!
//! The host writes [`Session::greeting`] when a connection opens, feeds the
//! bytes it reads to [`Session::receive`], then takes [`Event`]s from
//! [`Session::next_event`] until it returns `None`. Events that need the
//! mail account's data are answered with [`Session::authenticated`],
//! [`Session::mailboxes_listed`], [`Session::mailbox_read`] and, for a
//! fetch, [`Session::fetch_response`] for each message followed by
//! [`Session::fetch_finished`]. The session reads no further input until
//! the pending event is answered.
//!
//! Commands are parsed with `imap-codec`, whose types stay inside this module.

pub mod date;
mod fetch;
mod mailbox;
mod structure;

use std::{collections::VecDeque, fmt, mem, num::NonZeroU32};

use imap_codec::{
    AuthenticateDataCodec, CommandCodec, IdleDoneCodec,
    decode::Decoder,
    fragmentizer::{FragmentInfo, Fragmentizer, LiteralAnnouncement},
};
use imap_types::{
    auth::{AuthMechanism, AuthenticateData},
    command::{Command, CommandBody},
    core::{AString, LiteralMode},
    fetch::MacroOrMessageDataItemNames,
    mailbox::Mailbox,
    sequence::SequenceSet,
    status::StatusDataItemName,
};
use secrecy::SecretString;

use fetch::FetchItems;
pub use fetch::{Chunk, FetchResponse};
pub use mailbox::{MailboxRead, MailboxSnapshot, MessageSummary};

/// Largest command accepted, literals included.
///
/// Commands carry no message content until `APPEND` is supported, so this
/// only needs room for credentials, mailbox names and fetch item lists.
pub const MAX_COMMAND_SIZE: u32 = 64 * 1024;

/// The capabilities advertised before and after authentication.
const CAPABILITIES: &str = "IMAP4rev1 AUTH=PLAIN IDLE";

/// The flags a mailbox announces; none of them are stored yet.
const FLAGS: &str = r"(\Answered \Flagged \Deleted \Seen \Draft)";

/// Credentials a client presented with `LOGIN` or `AUTHENTICATE PLAIN`.
pub struct Credentials {
    /// The mail account's address as the client typed it.
    pub username: String,
    /// The mail account's password.
    pub password: SecretString,
}

impl fmt::Debug for Credentials {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter
            .debug_struct("Credentials")
            .finish_non_exhaustive()
    }
}

/// The outcome of checking [`Credentials`].
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Authentication {
    /// The credentials belong to a mail account; the host keeps its identity.
    Accepted,
    /// The address or password is wrong.
    Rejected,
    /// The check could not be completed; the client should retry.
    Unavailable,
}

/// A fetch the host performs one message at a time.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct FetchRequest {
    /// The opaque mailbox ID from the selected [`MailboxSnapshot`].
    pub mailbox_id: String,
    /// The messages to answer, in response order.
    pub messages: Vec<FetchTarget>,
    /// Whether [`Session::fetch_response`] needs each message's content.
    pub needs_content: bool,
}

/// One message of a [`FetchRequest`].
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct FetchTarget {
    /// The message sequence number in the selected mailbox.
    pub sequence: NonZeroU32,
    /// What the snapshot knows about the message.
    pub message: MessageSummary,
}

/// Something the host must act on.
#[derive(Debug)]
pub enum Event {
    /// Bytes to write to the client.
    Reply(Vec<u8>),
    /// The session waits for [`Session::authenticated`].
    Authenticate(Credentials),
    /// The session waits for [`Session::mailboxes_listed`] with every mailbox name.
    ListMailboxes,
    /// The session waits for [`Session::mailbox_read`] about this mailbox name.
    ReadMailbox(String),
    /// Refreshes the selected mailbox before completing NOOP.
    RefreshMailbox(String),
    /// The session waits for [`Session::fetch_response`] per message, then [`Session::fetch_finished`].
    Fetch(FetchRequest),
    /// The host closes the connection after writing earlier replies.
    Close,
}

/// One IMAP connection.
#[derive(Debug)]
pub struct Session {
    fragmentizer: Fragmentizer,
    events: VecDeque<Event>,
    state: State,
    selected: Option<Selected>,
    authenticated: bool,
}

#[derive(Debug)]
struct Selected {
    snapshot: MailboxSnapshot,
    name: String,
}

#[derive(Debug)]
enum State {
    Command,
    AuthenticatePlain(String),
    AwaitingAuthentication(String),
    AwaitingMailboxes(String, mailbox::ListPattern),
    AwaitingMailbox(String, String, MailboxPurpose),
    AwaitingFetch(String, FetchItems),
    AwaitingRefresh(String),
    Idle(String),
    Closed,
}

/// The state a command is valid in (RFC 3501 section 3).
#[derive(Clone, Copy, Debug)]
enum Access {
    NotAuthenticated,
    Authenticated,
    Selected,
}

#[derive(Debug)]
enum MailboxPurpose {
    Select { read_only: bool },
    Status(String, Vec<StatusDataItemName>),
}

impl Default for Session {
    fn default() -> Self {
        Self::new()
    }
}

impl Session {
    /// Starts a session in the not-authenticated state.
    #[must_use]
    pub fn new() -> Self {
        Self {
            fragmentizer: Fragmentizer::new(MAX_COMMAND_SIZE),
            events: VecDeque::new(),
            state: State::Command,
            selected: None,
            authenticated: false,
        }
    }

    /// Returns the greeting to write when the connection opens.
    #[must_use]
    pub fn greeting(&self) -> Vec<u8> {
        format!("* OK [CAPABILITY {CAPABILITIES}] Haku IMAP ready\r\n").into_bytes()
    }

    /// Adds bytes read from the client.
    pub fn receive(&mut self, bytes: &[u8]) {
        self.fragmentizer.enqueue_bytes(bytes);
    }

    /// Returns the next event, or `None` when the session needs more input or an answer.
    pub fn next_event(&mut self) -> Option<Event> {
        loop {
            if let Some(event) = self.events.pop_front() {
                return Some(event);
            }
            let progressed = match self.state {
                State::Command | State::AuthenticatePlain(_) | State::Idle(_) => {
                    self.read_message()
                }
                State::AwaitingAuthentication(_)
                | State::AwaitingMailboxes(..)
                | State::AwaitingMailbox(..)
                | State::AwaitingFetch(..)
                | State::AwaitingRefresh(_)
                | State::Closed => false,
            };
            if !progressed {
                return None;
            }
        }
    }

    /// Answers the pending [`Event::Authenticate`]; ignored when none is pending.
    pub fn authenticated(&mut self, outcome: Authentication) {
        let State::AwaitingAuthentication(tag) = mem::replace(&mut self.state, State::Command)
        else {
            return;
        };
        match outcome {
            Authentication::Accepted => {
                self.authenticated = true;
                self.reply(format!(
                    "{tag} OK [CAPABILITY {CAPABILITIES}] Authenticated"
                ));
            }
            Authentication::Rejected => {
                self.reply(format!(
                    "{tag} NO [AUTHENTICATIONFAILED] Invalid credentials"
                ));
            }
            Authentication::Unavailable => {
                self.reply(format!(
                    "{tag} NO [UNAVAILABLE] Authentication is unavailable, try again later"
                ));
            }
        }
    }

    /// Answers the pending [`Event::ListMailboxes`]; `None` means the list could not be read.
    pub fn mailboxes_listed(&mut self, names: Option<&[String]>) {
        let State::AwaitingMailboxes(tag, pattern) = mem::replace(&mut self.state, State::Command)
        else {
            return;
        };
        let Some(names) = names else {
            self.unavailable(&tag);
            return;
        };
        for name in names.iter().filter(|name| pattern.matches(name)) {
            self.events
                .push_back(Event::Reply(mailbox::list_response(pattern.command, name)));
        }
        self.reply(format!("{tag} OK {} completed", pattern.command));
    }

    /// Answers the pending [`Event::ReadMailbox`]; ignored when none is pending.
    pub fn mailbox_read(&mut self, read: MailboxRead) {
        let State::AwaitingMailbox(tag, name, purpose) =
            mem::replace(&mut self.state, State::Command)
        else {
            return;
        };
        let snapshot = match read {
            MailboxRead::Found(snapshot) => snapshot,
            MailboxRead::NotFound => {
                self.reply(format!("{tag} NO [NONEXISTENT] No such mailbox"));
                return;
            }
            MailboxRead::Unavailable => {
                self.unavailable(&tag);
                return;
            }
        };
        match purpose {
            MailboxPurpose::Select { read_only } => self.select(&tag, name, snapshot, read_only),
            MailboxPurpose::Status(name, items) => {
                self.events.push_back(Event::Reply(mailbox::status_response(
                    &name, &snapshot, &items,
                )));
                self.reply(format!("{tag} OK STATUS completed"));
            }
        }
    }

    /// The mailbox and persisted change counter to watch while the client idles.
    #[must_use]
    pub fn idle_mailbox(&self) -> Option<(&str, u64)> {
        let selected = self.selected.as_ref()?;
        matches!(self.state, State::Idle(_))
            .then_some((selected.name.as_str(), selected.snapshot.change_counter))
    }

    /// Applies a current mailbox snapshot to a selected session.
    pub fn mailbox_refreshed(&mut self, read: MailboxRead) {
        let found = matches!(&read, MailboxRead::Found(_));
        if let (MailboxRead::Found(snapshot), Some(selected)) = (read, &mut self.selected)
            && snapshot.id == selected.snapshot.id
            && snapshot.uid_validity == selected.snapshot.uid_validity
        {
            let exists = snapshot.messages.len();
            let changed = exists != selected.snapshot.messages.len();
            selected.snapshot = snapshot;
            if changed {
                self.reply(format!("* {exists} EXISTS"));
            }
        }
        if matches!(self.state, State::AwaitingRefresh(_))
            && let State::AwaitingRefresh(tag) = mem::replace(&mut self.state, State::Command)
        {
            if found {
                self.reply(format!("{tag} OK Completed"));
            } else {
                self.unavailable(&tag);
            }
        }
    }

    /// Renders one message of the pending [`Event::Fetch`].
    ///
    /// `content` is the message as stored, required when the request
    /// [needs content](FetchRequest::needs_content). Message sections are
    /// borrowed from `content` rather than copied, so a response holds
    /// little more memory than the message it answers.
    #[must_use]
    pub fn fetch_response<'m>(
        &self,
        target: &FetchTarget,
        content: Option<&'m [u8]>,
    ) -> FetchResponse<'m> {
        match &self.state {
            State::AwaitingFetch(_, items) => items.render(target, content),
            State::Command
            | State::AuthenticatePlain(_)
            | State::AwaitingAuthentication(_)
            | State::AwaitingMailboxes(..)
            | State::AwaitingMailbox(..)
            | State::AwaitingRefresh(_)
            | State::Idle(_)
            | State::Closed => FetchResponse::default(),
        }
    }

    /// Completes the pending [`Event::Fetch`]; `false` when a message could not be read.
    pub fn fetch_finished(&mut self, complete: bool) {
        let State::AwaitingFetch(tag, _) = mem::replace(&mut self.state, State::Command) else {
            return;
        };
        if complete {
            self.reply(format!("{tag} OK FETCH completed"));
        } else {
            self.unavailable(&tag);
        }
    }

    fn reply(&mut self, line: String) {
        let mut bytes = line.into_bytes();
        bytes.extend_from_slice(b"\r\n");
        self.events.push_back(Event::Reply(bytes));
    }

    fn unavailable(&mut self, tag: &str) {
        self.reply(format!(
            "{tag} NO [UNAVAILABLE] Mail data is unavailable, try again later"
        ));
    }

    fn close(&mut self) {
        self.state = State::Closed;
        self.events.push_back(Event::Close);
    }

    /// Reads one fragment; returns whether anything happened.
    fn read_message(&mut self) -> bool {
        let Some(fragment) = self.fragmentizer.progress() else {
            return false;
        };
        if let FragmentInfo::Line {
            announcement: Some(LiteralAnnouncement { mode, length }),
            ..
        } = fragment
        {
            self.announce_literal(mode, length);
            return true;
        }
        if self.fragmentizer.is_message_complete() {
            match mem::replace(&mut self.state, State::Command) {
                State::AuthenticatePlain(tag) => self.read_authenticate_data(&tag),
                State::Idle(tag) => {
                    let result = self.fragmentizer.decode_message(&IdleDoneCodec::default());
                    if result.is_ok() {
                        self.reply(format!("{tag} OK IDLE completed"));
                    } else {
                        self.reply(format!("{tag} BAD Expected DONE"));
                    }
                }
                State::Command
                | State::AwaitingAuthentication(_)
                | State::AwaitingMailboxes(..)
                | State::AwaitingMailbox(..)
                | State::AwaitingFetch(..)
                | State::AwaitingRefresh(_)
                | State::Closed => self.read_command(),
            }
        }
        true
    }

    fn announce_literal(&mut self, mode: LiteralMode, length: u32) {
        let fits = !self.fragmentizer.is_max_message_size_exceeded() && length <= MAX_COMMAND_SIZE;
        match (mode, fits) {
            (LiteralMode::Sync, true) => self.reply("+ Ready for literal data".to_owned()),
            (LiteralMode::Sync, false) => {
                let tag = self
                    .fragmentizer
                    .decode_tag()
                    .map(|tag| tag.inner().to_owned());
                // The client waits for a continuation that never comes, so
                // the literal it announced will not arrive.
                self.fragmentizer.skip_message();
                let tag = tag.unwrap_or_else(|| "*".to_owned());
                self.reply(format!("{tag} BAD Literal too large"));
            }
            // Non-synchronizing literals are not advertised; their data
            // follows at once and the size limit ends the command.
            (LiteralMode::NonSync, _) => {}
        }
    }

    fn read_authenticate_data(&mut self, tag: &str) {
        let data = match self
            .fragmentizer
            .decode_message(&AuthenticateDataCodec::default())
        {
            Ok(AuthenticateData::Continue(data)) => data.declassify().to_vec(),
            Ok(AuthenticateData::Cancel) => {
                self.reply(format!("{tag} BAD Authentication cancelled"));
                return;
            }
            Err(_) => {
                self.reply(format!("{tag} BAD Invalid authentication data"));
                return;
            }
        };
        self.authenticate_plain(tag, &data);
    }

    fn read_command(&mut self) {
        let decoded = if self.fragmentizer.is_max_message_size_exceeded() {
            Err("Command too long")
        } else {
            match CommandCodec::default().decode_static(self.fragmentizer.message_bytes()) {
                Ok((b"", command)) => Ok(command),
                Ok(_) | Err(_) => Err("Invalid command"),
            }
        };
        match decoded {
            Ok(command) => {
                let tag = command.tag.inner().to_owned();
                self.execute(&tag, command);
            }
            Err(text) => {
                let tag = self
                    .fragmentizer
                    .decode_tag()
                    .map_or_else(|| "*".to_owned(), |tag| tag.inner().to_owned());
                self.reply(format!("{tag} BAD {text}"));
            }
        }
    }

    fn noop(&mut self, tag: &str) {
        if let Some(selected) = &self.selected {
            self.events
                .push_back(Event::RefreshMailbox(selected.name.clone()));
            self.state = State::AwaitingRefresh(tag.to_owned());
        } else {
            self.reply(format!("{tag} OK Completed"));
        }
    }

    fn idle(&mut self, tag: &str) {
        if self.require(tag, Access::Authenticated) {
            self.reply("+ idling".to_owned());
            self.state = State::Idle(tag.to_owned());
        }
    }

    fn execute(&mut self, tag: &str, command: Command<'_>) {
        match command.body {
            CommandBody::Capability => self.execute_capability(tag),
            CommandBody::Noop => self.noop(tag),
            CommandBody::Idle => self.idle(tag),
            CommandBody::Logout => self.execute_logout(tag),
            CommandBody::Login { username, password } => {
                self.execute_login(tag, &username, password.declassify());
            }
            CommandBody::Authenticate {
                mechanism,
                initial_response,
            } => self.execute_authenticate(
                tag,
                &mechanism,
                initial_response.map(|data| data.declassify().to_vec()),
            ),
            CommandBody::Select { mailbox, .. } => {
                self.mailbox_command(tag, &mailbox, MailboxPurpose::Select { read_only: false });
            }
            CommandBody::Examine { mailbox, .. } => {
                self.mailbox_command(tag, &mailbox, MailboxPurpose::Select { read_only: true });
            }
            CommandBody::Status {
                mailbox,
                item_names,
            } => {
                let name = mailbox::name(&mailbox).unwrap_or_default();
                let purpose = MailboxPurpose::Status(name, item_names.into_owned());
                self.mailbox_command(tag, &mailbox, purpose);
            }
            CommandBody::List {
                reference,
                mailbox_wildcard,
            } => self.list(tag, "LIST", &reference, &mailbox_wildcard),
            CommandBody::Lsub {
                reference,
                mailbox_wildcard,
            } => self.list(tag, "LSUB", &reference, &mailbox_wildcard),
            CommandBody::Check => self.execute_check(tag),
            CommandBody::Close => self.execute_close(tag),
            CommandBody::Fetch {
                sequence_set,
                macro_or_item_names,
                uid,
                ..
            } => {
                self.execute_fetch(tag, &sequence_set, macro_or_item_names, uid);
            }
            CommandBody::Unselect
            | CommandBody::Create { .. }
            | CommandBody::Delete { .. }
            | CommandBody::Rename { .. }
            | CommandBody::Subscribe { .. }
            | CommandBody::Unsubscribe { .. }
            | CommandBody::Append { .. }
            | CommandBody::Expunge
            | CommandBody::ExpungeUid { .. }
            | CommandBody::Search { .. }
            | CommandBody::Sort { .. }
            | CommandBody::Thread { .. }
            | CommandBody::Store { .. }
            | CommandBody::Copy { .. }
            | CommandBody::Enable { .. }
            | CommandBody::Compress { .. }
            | CommandBody::GetQuota { .. }
            | CommandBody::GetQuotaRoot { .. }
            | CommandBody::SetQuota { .. }
            | CommandBody::Move { .. } => {
                self.execute_unsupported(tag);
            }
        }
    }

    fn execute_capability(&mut self, tag: &str) {
        self.reply(format!("* CAPABILITY {CAPABILITIES}"));
        self.reply(format!("{tag} OK CAPABILITY completed"));
    }

    fn execute_logout(&mut self, tag: &str) {
        self.reply("* BYE Logging out".to_owned());
        self.reply(format!("{tag} OK LOGOUT completed"));
        self.close();
    }

    fn execute_login(&mut self, tag: &str, username: &AString<'_>, password: &AString<'_>) {
        if self.require(tag, Access::NotAuthenticated) {
            self.login(tag, username, password);
        }
    }

    fn execute_authenticate(
        &mut self,
        tag: &str,
        mechanism: &AuthMechanism<'_>,
        initial_response: Option<Vec<u8>>,
    ) {
        if self.require(tag, Access::NotAuthenticated) {
            self.start_authenticate(tag, mechanism, initial_response);
        }
    }

    fn execute_check(&mut self, tag: &str) {
        if self.require(tag, Access::Selected) {
            self.reply(format!("{tag} OK CHECK completed"));
        }
    }

    fn execute_close(&mut self, tag: &str) {
        if self.require(tag, Access::Selected) {
            self.selected = None;
            self.reply(format!("{tag} OK CLOSE completed"));
        }
    }

    fn execute_fetch(
        &mut self,
        tag: &str,
        sequence_set: &SequenceSet,
        names: MacroOrMessageDataItemNames<'_>,
        uid: bool,
    ) {
        if self.require(tag, Access::Selected) {
            self.fetch(tag, sequence_set, names, uid);
        }
    }

    fn execute_unsupported(&mut self, tag: &str) {
        if self.require(tag, Access::Authenticated) {
            self.reply(format!("{tag} BAD Command not supported"));
        }
    }

    /// Answers `BAD` and returns false when the command is not valid in the current state.
    fn require(&mut self, tag: &str, access: Access) -> bool {
        let refusal = match access {
            Access::NotAuthenticated => self.authenticated.then_some("Already authenticated"),
            Access::Authenticated => {
                (!self.authenticated).then_some("Command not valid before authentication")
            }
            Access::Selected if !self.authenticated => {
                Some("Command not valid before authentication")
            }
            Access::Selected => self.selected.is_none().then_some("No mailbox selected"),
        };
        if let Some(text) = refusal {
            self.reply(format!("{tag} BAD {text}"));
        }
        refusal.is_none()
    }

    fn login(&mut self, tag: &str, username: &AString<'_>, password: &AString<'_>) {
        let (Ok(username), Ok(password)) = (
            std::str::from_utf8(username.as_ref()),
            std::str::from_utf8(password.as_ref()),
        ) else {
            self.reply(format!(
                "{tag} NO [AUTHENTICATIONFAILED] Invalid credentials"
            ));
            return;
        };
        self.request_authentication(tag, username.to_owned(), password.to_owned());
    }

    fn start_authenticate(
        &mut self,
        tag: &str,
        mechanism: &AuthMechanism<'_>,
        initial_response: Option<Vec<u8>>,
    ) {
        if !matches!(mechanism, AuthMechanism::Plain) {
            self.reply(format!("{tag} NO Unsupported authentication mechanism"));
            return;
        }
        if let Some(data) = initial_response {
            self.authenticate_plain(tag, &data);
        } else {
            self.state = State::AuthenticatePlain(tag.to_owned());
            self.reply("+ ".to_owned());
        }
    }

    /// Checks a SASL PLAIN message (RFC 4616): `authzid NUL authcid NUL password`.
    fn authenticate_plain(&mut self, tag: &str, data: &[u8]) {
        let mut fields = data.split(|&byte| byte == 0);
        let (Some(authorization), Some(username), Some(password), None) =
            (fields.next(), fields.next(), fields.next(), fields.next())
        else {
            self.reply(format!("{tag} BAD Invalid authentication data"));
            return;
        };
        let (Ok(username), Ok(password)) =
            (std::str::from_utf8(username), std::str::from_utf8(password))
        else {
            self.reply(format!(
                "{tag} NO [AUTHENTICATIONFAILED] Invalid credentials"
            ));
            return;
        };
        // Acting as another mail account is not supported.
        if !authorization.is_empty() && authorization != username.as_bytes() {
            self.reply(format!(
                "{tag} NO [AUTHORIZATIONFAILED] Cannot act as another mail account"
            ));
            return;
        }
        self.request_authentication(tag, username.to_owned(), password.to_owned());
    }

    fn request_authentication(&mut self, tag: &str, username: String, password: String) {
        self.state = State::AwaitingAuthentication(tag.to_owned());
        self.events.push_back(Event::Authenticate(Credentials {
            username,
            password: SecretString::from(password),
        }));
    }

    fn list(
        &mut self,
        tag: &str,
        command: &'static str,
        reference: &Mailbox<'_>,
        wildcard: &imap_types::mailbox::ListMailbox<'_>,
    ) {
        if !self.require(tag, Access::Authenticated) {
            return;
        }
        let pattern = mailbox::ListPattern::new(command, reference, wildcard);
        if pattern.is_delimiter_query() {
            self.events
                .push_back(Event::Reply(mailbox::delimiter_response(command)));
            self.reply(format!("{tag} OK {command} completed"));
            return;
        }
        self.state = State::AwaitingMailboxes(tag.to_owned(), pattern);
        self.events.push_back(Event::ListMailboxes);
    }

    fn mailbox_command(&mut self, tag: &str, mailbox: &Mailbox<'_>, purpose: MailboxPurpose) {
        if !self.require(tag, Access::Authenticated) {
            return;
        }
        if matches!(purpose, MailboxPurpose::Select { .. }) {
            // A failed SELECT leaves no mailbox selected (RFC 3501 section 6.3.1).
            self.selected = None;
        }
        let Some(name) = mailbox::name(mailbox) else {
            self.reply(format!("{tag} NO [NONEXISTENT] No such mailbox"));
            return;
        };
        self.state = State::AwaitingMailbox(tag.to_owned(), name.clone(), purpose);
        self.events.push_back(Event::ReadMailbox(name));
    }

    fn select(&mut self, tag: &str, name: String, snapshot: MailboxSnapshot, read_only: bool) {
        let exists = snapshot.messages.len();
        self.reply(format!("* FLAGS {FLAGS}"));
        self.reply(format!("* {exists} EXISTS"));
        self.reply("* 0 RECENT".to_owned());
        if exists > 0 {
            // No message has been seen yet: flags are not stored.
            self.reply("* OK [UNSEEN 1] First unseen message".to_owned());
        }
        self.reply("* OK [PERMANENTFLAGS ()] Flags are not stored yet".to_owned());
        self.reply(format!(
            "* OK [UIDVALIDITY {}] UIDs valid",
            snapshot.uid_validity
        ));
        self.reply(format!(
            "* OK [UIDNEXT {}] Predicted next UID",
            snapshot.uid_next
        ));
        let (code, command) = if read_only {
            ("READ-ONLY", "EXAMINE")
        } else {
            ("READ-WRITE", "SELECT")
        };
        self.reply(format!("{tag} OK [{code}] {command} completed"));
        self.selected = Some(Selected { snapshot, name });
    }

    fn fetch(
        &mut self,
        tag: &str,
        sequence_set: &SequenceSet,
        names: MacroOrMessageDataItemNames<'_>,
        uid: bool,
    ) {
        let Some(selected) = &self.selected else {
            return;
        };
        let Ok(items) = FetchItems::new(names, uid) else {
            self.reply(format!("{tag} BAD Unsupported FETCH item"));
            return;
        };
        let messages = selected.snapshot.resolve(sequence_set, uid);
        if messages.is_empty() {
            self.reply(format!("{tag} OK FETCH completed"));
            return;
        }
        let request = FetchRequest {
            mailbox_id: selected.snapshot.id.clone(),
            messages,
            needs_content: items.needs_content(),
        };
        self.state = State::AwaitingFetch(tag.to_owned(), items);
        self.events.push_back(Event::Fetch(request));
    }
}

#[cfg(test)]
mod tests;
