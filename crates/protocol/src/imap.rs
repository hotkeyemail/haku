//! The `IMAP4rev1` session, as a state machine that does no I/O.
//!
//! The host writes [`Session::greeting`] when a connection opens, feeds the
//! bytes it reads to [`Session::receive`], then takes [`Event`]s from
//! [`Session::next_event`] until it returns `None`. Events that need the
//! mail account's data are answered with [`Session::authenticated`],
//! [`Session::mailboxes_listed`], [`Session::mailbox_read`] and the
//! corresponding completion methods. The session reads no further input until
//! the pending event is answered.
//!
//! Commands are parsed with `imap-codec`, whose types stay inside this module.

pub mod date;
mod fetch;
pub use fetch::message_metadata;
mod mailbox;
mod search;
mod structure;

use std::{collections::VecDeque, fmt, mem, num::NonZeroU32};

use haku_core::message::Uid;
use imap_codec::{
    AuthenticateDataCodec, CommandCodec, IdleDoneCodec,
    decode::Decoder,
    fragmentizer::{FragmentInfo, Fragmentizer, LiteralAnnouncement},
};
use imap_types::{
    auth::{AuthMechanism, AuthenticateData},
    command::{Command, CommandBody},
    core::{AString, Charset, LiteralMode},
    datetime::DateTime,
    extensions::binary::LiteralOrLiteral8,
    fetch::MacroOrMessageDataItemNames,
    flag::{Flag, StoreResponse, StoreType},
    mailbox::Mailbox,
    search::SearchKey,
    sequence::SequenceSet,
    status::StatusDataItemName,
};
use secrecy::SecretString;

use fetch::FetchItems;
pub use fetch::{Chunk, FetchResponse};
pub use mailbox::{MailboxRead, MailboxSnapshot, MessageSummary, SubscribedMailbox};
pub use search::SearchCriteria;

/// Largest non-`APPEND` command accepted, literals included.
pub const MAX_COMMAND_SIZE: u32 = 64 * 1024;

/// Default maximum message size accepted in `APPEND` when the host specifies none (25 MiB).
pub const DEFAULT_MAX_APPEND_SIZE: u64 = 25 * 1024 * 1024;

/// The capabilities advertised before and after authentication.
const CAPABILITIES: &str = "IMAP4rev1 AUTH=PLAIN IDLE MOVE";

/// Flags clients can permanently change in a read-write mailbox.
const PERMANENT_FLAGS: &str = r"\Answered \Flagged \Deleted \Seen \Draft \*";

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
    /// UIDs of unseen messages that must be marked `\Seen` because of a non-`.PEEK` fetch.
    pub mark_seen_uids: Vec<Uid>,
}

/// One message of a [`FetchRequest`].
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct FetchTarget {
    /// Whether [`Session::fetch_response`] needs this message's content.
    pub needs_content: bool,
    /// The message sequence number in the selected mailbox.
    pub sequence: NonZeroU32,
    /// What the snapshot knows about the message.
    pub message: MessageSummary,
}

/// Outcome of `CREATE`, `DELETE`, `RENAME`, `SUBSCRIBE` or `UNSUBSCRIBE`.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum MailboxMutationResult {
    /// The operation completed.
    Ok,
    /// A mailbox with that name already exists.
    AlreadyExists,
    /// The named mailbox does not exist.
    NotFound,
    /// The mailbox name is invalid.
    InvalidName,
    /// `INBOX` cannot be created.
    CannotCreateInbox,
    /// `INBOX` cannot be deleted.
    CannotDeleteInbox,
    /// A mailbox cannot be renamed to `INBOX`.
    CannotRenameToInbox,
    /// Mail data was temporarily unavailable.
    Unavailable,
}

/// How [`StoreRequest`] updates message flags.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum FlagUpdateMode {
    /// Replace all flags (except `\Recent`) with the provided set.
    Replace,
    /// Add the provided flags.
    Add,
    /// Remove the provided flags.
    Remove,
}

/// Flag update requested by `STORE` or `UID STORE`.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct StoreRequest {
    /// The selected mailbox ID.
    pub mailbox_id: String,
    /// UIDs of the target messages.
    pub uids: Vec<Uid>,
    /// Update mode (`FLAGS`, `+FLAGS`, `-FLAGS`).
    pub mode: FlagUpdateMode,
    /// Whether `\Deleted` is in the argument list.
    pub deleted: bool,
    /// Keywords in the argument list.
    pub keywords: Vec<String>,
}

/// Resulting flags of one message after `STORE`.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct StoredFlags {
    /// The message's UID in the mailbox.
    pub uid: Uid,
    /// Whether `\Deleted` is set in this mailbox.
    pub deleted: bool,
    /// Persistent keywords on the message.
    pub keywords: Vec<String>,
}

/// Outcome of [`Event::StoreFlags`].
#[derive(Clone, Debug, Eq, PartialEq)]
pub enum StoreResult {
    /// Flags were updated (or read if unchanged).
    Completed {
        /// The mail account's change counter after the operation.
        change_counter: u64,
        /// Resulting flags for each matching message.
        messages: Vec<StoredFlags>,
    },
    /// The mailbox no longer exists.
    NotFound,
    /// Mail data was temporarily unavailable.
    Unavailable,
}

/// Message transfer requested by `COPY` or `MOVE`.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct TransferRequest {
    /// The selected source mailbox ID.
    pub source_mailbox_id: String,
    /// The destination mailbox name.
    pub destination_name: String,
    /// UIDs to copy or move.
    pub uids: Vec<Uid>,
}

/// Outcome of [`Event::CopyMessages`] or [`Event::MoveMessages`].
#[derive(Clone, Debug, Eq, PartialEq)]
pub enum TransferResult {
    /// Messages were copied or moved.
    Completed {
        /// Destination mailbox's UIDVALIDITY.
        destination_uid_validity: NonZeroU32,
        /// Source UIDs transferred, in ascending UID order.
        source_uids: Vec<Uid>,
        /// Assigned destination UIDs, paired 1-to-1 with `source_uids`.
        destination_uids: Vec<Uid>,
        /// The mail account's change counter after the operation.
        change_counter: u64,
    },
    /// The source mailbox no longer exists.
    SourceNotFound,
    /// The destination mailbox does not exist.
    DestinationNotFound,
    /// Mail data was temporarily unavailable.
    Unavailable,
}

/// Expunge requested by `EXPUNGE`, `UID EXPUNGE` or `CLOSE`.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct ExpungeRequest {
    /// The selected mailbox ID.
    pub mailbox_id: String,
    /// Optional UID filter (`UID EXPUNGE`).
    pub uids: Option<Vec<Uid>>,
}

/// Outcome of [`Event::ExpungeMailbox`].
#[derive(Clone, Debug, Eq, PartialEq)]
pub enum ExpungeResult {
    /// Expunge completed.
    Completed {
        /// The mail account's change counter after the operation.
        change_counter: u64,
        /// UIDs permanently removed, in ascending UID order.
        expunged_uids: Vec<Uid>,
    },
    /// The mailbox no longer exists.
    NotFound,
    /// Mail data was temporarily unavailable.
    Unavailable,
}

/// Message upload requested by `APPEND`.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct AppendRequest {
    /// Destination mailbox name.
    pub mailbox_name: String,
    /// Optional internal date in seconds since the Unix epoch.
    pub received_at: Option<i64>,
    /// Whether `\Deleted` is initially set.
    pub deleted: bool,
    /// Initial persistent keywords.
    pub keywords: Vec<String>,
    /// Raw RFC 5322 message bytes.
    pub message: Vec<u8>,
}

/// Outcome of [`Event::AppendMessage`].
#[derive(Clone, Debug, Eq, PartialEq)]
pub enum AppendResult {
    /// Message was stored in the destination mailbox.
    Appended {
        /// Destination mailbox's UIDVALIDITY.
        uid_validity: NonZeroU32,
        /// Assigned UID in the destination mailbox.
        uid: Uid,
        /// The mail account's change counter after the operation.
        change_counter: u64,
        /// Stored message size in octets.
        size: u64,
        /// Stored internal date in seconds since the Unix epoch.
        received_at: i64,
        /// Whether `\Deleted` is set.
        deleted: bool,
        /// Stored persistent keywords.
        keywords: Vec<String>,
        /// Encoded IMAP envelope and body structure.
        imap_metadata: haku_core::message::ImapMetadata,
    },
    /// The destination mailbox does not exist (`[TRYCREATE]`).
    MailboxNotFound,
    /// The message exceeded the maximum allowed size (`[TOOBIG]`).
    MessageTooLarge,
    /// Mail data was temporarily unavailable.
    Unavailable,
}

/// Search requested by `SEARCH` or `UID SEARCH`.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct SearchRequest {
    /// The selected mailbox ID.
    pub mailbox_id: String,
    /// Search criteria to evaluate.
    pub criteria: SearchCriteria,
}

/// Outcome of [`Event::SearchMailbox`].
#[derive(Clone, Debug, Eq, PartialEq)]
pub enum SearchResult {
    /// Search completed with matching UIDs in ascending UID order.
    Found(Vec<Uid>),
    /// The mailbox no longer exists.
    NotFound,
    /// Mail data was temporarily unavailable.
    Unavailable,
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
    /// The session waits for [`Session::subscribed_mailboxes_listed`] with subscribed names.
    ListSubscribedMailboxes,
    /// The session waits for [`Session::mailbox_read`] about this mailbox name.
    ReadMailbox(String),
    /// Refreshes the selected mailbox before completing `NOOP`.
    RefreshMailbox(String),
    /// The session waits for [`Session::fetch_response`] per message, then [`Session::fetch_finished`].
    Fetch(FetchRequest),
    /// The session waits for [`Session::mailbox_mutated`].
    CreateMailbox(String),
    /// The session waits for [`Session::mailbox_mutated`].
    DeleteMailbox(String),
    /// The session waits for [`Session::mailbox_mutated`].
    RenameMailbox {
        /// Current mailbox name.
        from: String,
        /// New mailbox name.
        to: String,
    },
    /// The session waits for [`Session::mailbox_mutated`].
    SubscribeMailbox {
        /// Mailbox name.
        name: String,
        /// `true` for `SUBSCRIBE`, `false` for `UNSUBSCRIBE`.
        subscribed: bool,
    },
    /// The session waits for [`Session::flags_stored`].
    StoreFlags(StoreRequest),
    /// The session waits for [`Session::messages_copied`].
    CopyMessages(TransferRequest),
    /// The session waits for [`Session::messages_moved`].
    MoveMessages(TransferRequest),
    /// The session waits for [`Session::mailbox_expunged`].
    ExpungeMailbox(ExpungeRequest),
    /// The session waits for [`Session::message_appended`].
    AppendMessage(AppendRequest),
    /// The session waits for [`Session::mailbox_searched`].
    SearchMailbox(SearchRequest),
    /// Upgrade the connection to TLS before processing more input.
    StartTls,
    /// The host closes the connection after writing earlier replies.
    Close,
}

/// One IMAP connection.
#[derive(Debug)]
pub struct Session {
    fragmentizer: Fragmentizer,
    max_message_size: u32,
    events: VecDeque<Event>,
    state: State,
    selected: Option<Selected>,
    authenticated: bool,
    secured: bool,
}

#[derive(Debug)]
struct Selected {
    snapshot: MailboxSnapshot,
    name: String,
    read_only: bool,
}

impl Selected {
    fn copy_entries(&self, source_uids: &[Uid], destination_uids: &[Uid]) -> Vec<MessageSummary> {
        source_uids
            .iter()
            .zip(destination_uids)
            .filter_map(|(source_uid, dest_uid)| {
                let mut copied = self
                    .snapshot
                    .messages
                    .iter()
                    .find(|entry| entry.uid == *source_uid)?
                    .clone();
                copied.uid = *dest_uid;
                Some(copied)
            })
            .collect()
    }

    fn append_transferred(
        &mut self,
        entries: Vec<MessageSummary>,
        destination_uids: &[Uid],
    ) -> String {
        self.snapshot.messages.extend(entries);
        if let Some(last_uid) = destination_uids.last() {
            self.snapshot.uid_next =
                NonZeroU32::new(last_uid.get().saturating_add(1)).unwrap_or(self.snapshot.uid_next);
        }
        format!("* {} EXISTS", self.snapshot.messages.len())
    }

    fn apply_move(
        &mut self,
        destination_name: &str,
        source_uids: &[Uid],
        destination_uids: &[Uid],
        change_counter: u64,
    ) -> Vec<String> {
        self.snapshot.change_counter = change_counter;
        let same_mailbox = self.name == destination_name;
        let moved_entries = if same_mailbox {
            self.copy_entries(source_uids, destination_uids)
        } else {
            Vec::new()
        };
        let mut lines = Vec::new();
        for uid in source_uids {
            if let Some(index) = self
                .snapshot
                .messages
                .iter()
                .position(|entry| entry.uid == *uid)
            {
                self.snapshot.messages.remove(index);
                lines.push(format!("* {} EXPUNGE", index + 1));
            }
        }
        if same_mailbox && !moved_entries.is_empty() {
            lines.push(self.append_transferred(moved_entries, destination_uids));
        }
        lines
    }
}

#[derive(Debug)]
enum State {
    Command,
    AuthenticatePlain(String),
    AwaitingAuthentication(String),
    AwaitingMailboxes(String, mailbox::ListPattern),
    AwaitingSubscribedMailboxes(String, mailbox::ListPattern),
    AwaitingMailbox(String, String, MailboxPurpose),
    AwaitingFetch {
        tag: String,
        items: FetchItems,
        mark_seen_uids: Vec<Uid>,
    },
    AwaitingRefresh(String),
    AwaitingMailboxMutation(String, MailboxMutationKind),
    AwaitingStore {
        tag: String,
        uid: bool,
        silent: bool,
    },
    AwaitingCopy {
        tag: String,
        destination_name: String,
    },
    AwaitingMove {
        tag: String,
        destination_name: String,
    },
    AwaitingExpunge {
        tag: String,
        silent_close: bool,
    },
    AwaitingAppend {
        tag: String,
        mailbox_name: String,
    },
    AwaitingSearch {
        tag: String,
        uid: bool,
    },
    Idle(String),
    AwaitingTls,
    Closed,
}

#[derive(Debug)]
enum MailboxMutationKind {
    Create,
    Delete(String),
    Rename { from: String, to: String },
    Subscribe,
    Unsubscribe,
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
    /// Starts a session in the not-authenticated state with the default 25 MiB `APPEND` limit.
    #[must_use]
    pub fn new() -> Self {
        Self::with_max_message_size(DEFAULT_MAX_APPEND_SIZE)
    }

    /// Starts a session in the not-authenticated state with a configured `APPEND` limit.
    #[must_use]
    pub fn with_max_message_size(max_message_size: u64) -> Self {
        let max_message_size = u32::try_from(max_message_size).unwrap_or(u32::MAX);
        Self {
            fragmentizer: Fragmentizer::new(max_message_size.saturating_add(MAX_COMMAND_SIZE)),
            max_message_size,
            events: VecDeque::new(),
            state: State::Command,
            selected: None,
            authenticated: false,
            secured: true,
        }
    }

    /// Starts a plaintext session requiring TLS before authentication.
    #[must_use]
    pub fn plaintext(max_message_size: u64) -> Self {
        let mut session = Self::with_max_message_size(max_message_size);
        session.secured = false;
        session
    }

    /// Completes a TLS upgrade and discards buffered plaintext.
    pub fn tls_started(&mut self) {
        if matches!(self.state, State::AwaitingTls) {
            self.fragmentizer =
                Fragmentizer::new(self.max_message_size.saturating_add(MAX_COMMAND_SIZE));
            self.secured = true;
            self.state = State::Command;
        }
    }

    fn capabilities(&self) -> &'static str {
        if self.secured {
            CAPABILITIES
        } else {
            "IMAP4rev1 STARTTLS LOGINDISABLED IDLE MOVE"
        }
    }

    /// Returns the greeting to write when the connection opens.
    #[must_use]
    pub fn greeting(&self) -> Vec<u8> {
        format!(
            "* OK [CAPABILITY {}] Haku IMAP ready\r\n",
            self.capabilities()
        )
        .into_bytes()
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
                | State::AwaitingSubscribedMailboxes(..)
                | State::AwaitingMailbox(..)
                | State::AwaitingFetch { .. }
                | State::AwaitingRefresh(_)
                | State::AwaitingMailboxMutation(..)
                | State::AwaitingStore { .. }
                | State::AwaitingCopy { .. }
                | State::AwaitingMove { .. }
                | State::AwaitingExpunge { .. }
                | State::AwaitingAppend { .. }
                | State::AwaitingSearch { .. }
                | State::AwaitingTls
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

    /// Answers the pending [`Event::ListSubscribedMailboxes`]; `None` means unavailable.
    pub fn subscribed_mailboxes_listed(&mut self, entries: Option<&[SubscribedMailbox]>) {
        let State::AwaitingSubscribedMailboxes(tag, pattern) =
            mem::replace(&mut self.state, State::Command)
        else {
            return;
        };
        let Some(entries) = entries else {
            self.unavailable(&tag);
            return;
        };
        for reply in mailbox::lsub_responses(&pattern, entries) {
            self.events.push_back(Event::Reply(reply));
        }
        self.reply(format!("{tag} OK LSUB completed"));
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

    /// Answers a pending mailbox mutation event (`CREATE`, `DELETE`, `RENAME`, `SUBSCRIBE`).
    pub fn mailbox_mutated(&mut self, outcome: MailboxMutationResult) {
        let State::AwaitingMailboxMutation(tag, kind) =
            mem::replace(&mut self.state, State::Command)
        else {
            return;
        };
        match outcome {
            MailboxMutationResult::Ok => {
                self.apply_local_mailbox_mutation(&kind);
                self.reply(format!("{tag} OK {} completed", kind.command_name()));
            }
            MailboxMutationResult::AlreadyExists => {
                self.reply(format!("{tag} NO [ALREADYEXISTS] Mailbox already exists"));
            }
            MailboxMutationResult::NotFound => {
                self.reply(format!("{tag} NO [NONEXISTENT] No such mailbox"));
            }
            MailboxMutationResult::InvalidName => {
                self.reply(format!("{tag} NO Invalid mailbox name"));
            }
            MailboxMutationResult::CannotCreateInbox => {
                self.reply(format!("{tag} NO Cannot create INBOX"));
            }
            MailboxMutationResult::CannotDeleteInbox => {
                self.reply(format!("{tag} NO Cannot delete INBOX"));
            }
            MailboxMutationResult::CannotRenameToInbox => {
                self.reply(format!("{tag} NO Cannot rename to INBOX"));
            }
            MailboxMutationResult::Unavailable => self.unavailable(&tag),
        }
    }

    fn apply_local_mailbox_mutation(&mut self, kind: &MailboxMutationKind) {
        let Some(selected) = &mut self.selected else {
            return;
        };
        match kind {
            MailboxMutationKind::Delete(name) if selected.name == *name => {
                self.selected = None;
            }
            MailboxMutationKind::Rename { from, to } => {
                if from == "INBOX" && selected.name == "INBOX" {
                    selected.snapshot.messages.clear();
                } else if selected.name == *from {
                    selected.name.clone_from(to);
                } else if let Some(rest) = selected.name.strip_prefix(&format!("{from}/")) {
                    selected.name = format!("{to}/{rest}");
                }
            }
            MailboxMutationKind::Create
            | MailboxMutationKind::Delete(_)
            | MailboxMutationKind::Subscribe
            | MailboxMutationKind::Unsubscribe => {}
        }
    }

    /// Answers the pending [`Event::StoreFlags`].
    pub fn flags_stored(&mut self, result: StoreResult) {
        let State::AwaitingStore { tag, uid, silent } =
            mem::replace(&mut self.state, State::Command)
        else {
            return;
        };
        let (change_counter, messages) = match result {
            StoreResult::Completed {
                change_counter,
                messages,
            } => (change_counter, messages),
            StoreResult::NotFound => {
                self.reply(format!("{tag} NO [NONEXISTENT] No such mailbox"));
                return;
            }
            StoreResult::Unavailable => {
                self.unavailable(&tag);
                return;
            }
        };
        let mut replies = Vec::new();
        if let Some(selected) = &mut self.selected {
            selected.snapshot.change_counter = change_counter;
            for updated in &messages {
                if let Some((index, entry)) = selected
                    .snapshot
                    .messages
                    .iter_mut()
                    .enumerate()
                    .find(|(_, entry)| entry.uid == updated.uid)
                {
                    entry.deleted = updated.deleted;
                    entry.keywords.clone_from(&updated.keywords);
                    if !silent {
                        let seq = index + 1;
                        let flags = mailbox::format_flags(entry.deleted, &entry.keywords);
                        if uid {
                            replies
                                .push(format!("* {seq} FETCH (UID {} FLAGS ({flags}))", entry.uid));
                        } else {
                            replies.push(format!("* {seq} FETCH (FLAGS ({flags}))"));
                        }
                    }
                }
            }
        }
        for line in replies {
            self.reply(line);
        }
        self.reply(format!("{tag} OK STORE completed"));
    }

    /// Answers the pending [`Event::CopyMessages`].
    pub fn messages_copied(&mut self, result: TransferResult) {
        let State::AwaitingCopy {
            tag,
            destination_name,
        } = mem::replace(&mut self.state, State::Command)
        else {
            return;
        };
        match result {
            TransferResult::Completed {
                destination_uid_validity,
                source_uids,
                destination_uids,
                change_counter,
            } => {
                let exists_line = self.selected.as_mut().and_then(|selected| {
                    if selected.name != destination_name || destination_uids.is_empty() {
                        return None;
                    }
                    selected.snapshot.change_counter = change_counter;
                    let entries = selected.copy_entries(&source_uids, &destination_uids);
                    Some(selected.append_transferred(entries, &destination_uids))
                });
                if let Some(line) = exists_line {
                    self.reply(line);
                }
                if source_uids.is_empty() {
                    self.reply(format!("{tag} OK COPY completed"));
                } else {
                    self.reply(format!(
                        "{tag} OK [COPYUID {destination_uid_validity} {} {}] COPY completed",
                        search::format_uid_set(&source_uids),
                        search::format_uid_set(&destination_uids),
                    ));
                }
            }
            TransferResult::SourceNotFound => {
                self.reply(format!("{tag} NO [NONEXISTENT] Source mailbox missing"));
            }
            TransferResult::DestinationNotFound => {
                self.reply(format!("{tag} NO [TRYCREATE] No such mailbox"));
            }
            TransferResult::Unavailable => self.unavailable(&tag),
        }
    }

    /// Answers the pending [`Event::MoveMessages`].
    pub fn messages_moved(&mut self, result: TransferResult) {
        let State::AwaitingMove {
            tag,
            destination_name,
        } = mem::replace(&mut self.state, State::Command)
        else {
            return;
        };
        match result {
            TransferResult::Completed {
                destination_uid_validity,
                source_uids,
                destination_uids,
                change_counter,
            } => {
                if !source_uids.is_empty() {
                    self.reply(format!(
                        "* OK [COPYUID {destination_uid_validity} {} {}] Moved",
                        search::format_uid_set(&source_uids),
                        search::format_uid_set(&destination_uids),
                    ));
                    let lines = self.selected.as_mut().map_or_default(|selected| {
                        selected.apply_move(
                            &destination_name,
                            &source_uids,
                            &destination_uids,
                            change_counter,
                        )
                    });
                    for line in lines {
                        self.reply(line);
                    }
                }
                self.reply(format!("{tag} OK MOVE completed"));
            }
            TransferResult::SourceNotFound => {
                self.reply(format!("{tag} NO [NONEXISTENT] Source mailbox missing"));
            }
            TransferResult::DestinationNotFound => {
                self.reply(format!("{tag} NO [TRYCREATE] No such mailbox"));
            }
            TransferResult::Unavailable => self.unavailable(&tag),
        }
    }

    /// Answers the pending [`Event::ExpungeMailbox`] (for `EXPUNGE`, `UID EXPUNGE`, or `CLOSE`).
    pub fn mailbox_expunged(&mut self, result: ExpungeResult) {
        let State::AwaitingExpunge { tag, silent_close } =
            mem::replace(&mut self.state, State::Command)
        else {
            return;
        };
        if silent_close {
            self.selected = None;
            match result {
                ExpungeResult::Completed { .. } | ExpungeResult::NotFound => {
                    self.reply(format!("{tag} OK CLOSE completed"));
                }
                ExpungeResult::Unavailable => self.unavailable(&tag),
            }
            return;
        }
        match result {
            ExpungeResult::Completed {
                change_counter,
                expunged_uids,
            } => {
                if let Some(selected) = &mut self.selected {
                    selected.snapshot.change_counter = change_counter;
                    let mut lines = Vec::new();
                    for uid in &expunged_uids {
                        if let Some(index) = selected
                            .snapshot
                            .messages
                            .iter()
                            .position(|entry| entry.uid == *uid)
                        {
                            selected.snapshot.messages.remove(index);
                            lines.push(format!("* {} EXPUNGE", index + 1));
                        }
                    }
                    for line in lines {
                        self.reply(line);
                    }
                }
                self.reply(format!("{tag} OK EXPUNGE completed"));
            }
            ExpungeResult::NotFound => {
                self.reply(format!("{tag} NO [NONEXISTENT] No such mailbox"));
            }
            ExpungeResult::Unavailable => self.unavailable(&tag),
        }
    }

    /// Answers the pending [`Event::AppendMessage`].
    pub fn message_appended(&mut self, result: AppendResult) {
        let State::AwaitingAppend { tag, mailbox_name } =
            mem::replace(&mut self.state, State::Command)
        else {
            return;
        };
        match result {
            AppendResult::Appended {
                uid_validity,
                uid,
                change_counter,
                size,
                received_at,
                deleted,
                keywords,
                imap_metadata,
            } => {
                let exists_line = if let Some(selected) = &mut self.selected
                    && selected.name == mailbox_name
                {
                    selected.snapshot.change_counter = change_counter;
                    selected.snapshot.uid_next = NonZeroU32::new(uid.get().saturating_add(1))
                        .unwrap_or(selected.snapshot.uid_next);
                    selected.snapshot.messages.push(MessageSummary {
                        uid,
                        size,
                        received_at,
                        deleted,
                        keywords,
                        envelope: Some(imap_metadata.envelope),
                        body_structure: Some(imap_metadata.body_structure),
                    });
                    Some(format!("* {} EXISTS", selected.snapshot.messages.len()))
                } else {
                    None
                };
                if let Some(line) = exists_line {
                    self.reply(line);
                }
                self.reply(format!(
                    "{tag} OK [APPENDUID {uid_validity} {uid}] APPEND completed"
                ));
            }
            AppendResult::MailboxNotFound => {
                self.reply(format!("{tag} NO [TRYCREATE] No such mailbox"));
            }
            AppendResult::MessageTooLarge => {
                self.reply(format!("{tag} NO [TOOBIG] Message exceeds maximum size"));
            }
            AppendResult::Unavailable => self.unavailable(&tag),
        }
    }

    /// Answers the pending [`Event::SearchMailbox`].
    pub fn mailbox_searched(&mut self, result: SearchResult) {
        let State::AwaitingSearch { tag, uid } = mem::replace(&mut self.state, State::Command)
        else {
            return;
        };
        let matching_uids = match result {
            SearchResult::Found(uids) => uids,
            SearchResult::NotFound => {
                self.reply(format!("{tag} NO [NONEXISTENT] No such mailbox"));
                return;
            }
            SearchResult::Unavailable => {
                self.unavailable(&tag);
                return;
            }
        };
        let mut numbers = Vec::new();
        if let Some(selected) = &self.selected {
            for (index, message) in selected.snapshot.messages.iter().enumerate() {
                if matching_uids.binary_search(&message.uid).is_ok() {
                    if uid {
                        numbers.push(message.uid.to_string());
                    } else {
                        numbers.push((index + 1).to_string());
                    }
                }
            }
        }
        if numbers.is_empty() {
            self.reply("* SEARCH".to_owned());
        } else {
            self.reply(format!("* SEARCH {}", numbers.join(" ")));
        }
        self.reply(format!("{tag} OK SEARCH completed"));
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
            let mut replies = Vec::new();
            let mut remaining = selected.snapshot.messages.clone();
            let mut index = 0;
            while index < remaining.len() {
                let uid = remaining[index].uid;
                if snapshot.messages.iter().any(|entry| entry.uid == uid) {
                    index += 1;
                } else {
                    remaining.remove(index);
                    replies.push(format!("* {} EXPUNGE", index + 1));
                }
            }
            for (seq_idx, old) in remaining.iter().enumerate() {
                if let Some(new) = snapshot.messages.iter().find(|entry| entry.uid == old.uid)
                    && (new.deleted != old.deleted || new.keywords != old.keywords)
                {
                    let flags = mailbox::format_flags(new.deleted, &new.keywords);
                    replies.push(format!("* {} FETCH (FLAGS ({flags}))", seq_idx + 1));
                }
            }
            if snapshot.messages.len() > remaining.len() {
                replies.push(format!("* {} EXISTS", snapshot.messages.len()));
            }
            selected.snapshot = snapshot;
            for line in replies {
                self.reply(line);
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
    /// [needs content](FetchTarget::needs_content). Message sections are
    /// borrowed from `content` rather than copied, so a response holds
    /// little more memory than the message it answers.
    #[must_use]
    pub fn fetch_response<'m>(
        &self,
        target: &FetchTarget,
        content: Option<&'m [u8]>,
    ) -> FetchResponse<'m> {
        let read_only = self
            .selected
            .as_ref()
            .is_none_or(|selected| selected.read_only);
        match &self.state {
            State::AwaitingFetch { items, .. } => items.render(target, content, read_only),
            State::Command
            | State::AuthenticatePlain(_)
            | State::AwaitingAuthentication(_)
            | State::AwaitingMailboxes(..)
            | State::AwaitingSubscribedMailboxes(..)
            | State::AwaitingMailbox(..)
            | State::AwaitingRefresh(_)
            | State::AwaitingMailboxMutation(..)
            | State::AwaitingStore { .. }
            | State::AwaitingCopy { .. }
            | State::AwaitingMove { .. }
            | State::AwaitingExpunge { .. }
            | State::AwaitingAppend { .. }
            | State::AwaitingSearch { .. }
            | State::Idle(_)
            | State::AwaitingTls
            | State::Closed => FetchResponse::default(),
        }
    }

    /// Completes the pending [`Event::Fetch`]; `false` when a message could not be read.
    ///
    /// Pass `change_counter` when the fetch updated `\Seen` flags on Compute so the
    /// selected snapshot's counter stays in sync with the database.
    pub fn fetch_finished(&mut self, complete: bool, change_counter: Option<u64>) {
        let State::AwaitingFetch {
            tag,
            mark_seen_uids,
            ..
        } = mem::replace(&mut self.state, State::Command)
        else {
            return;
        };
        if complete {
            if let Some(selected) = &mut self.selected {
                if let Some(change_counter) = change_counter {
                    selected.snapshot.change_counter = change_counter;
                }
                for uid in mark_seen_uids {
                    if let Some(entry) = selected
                        .snapshot
                        .messages
                        .iter_mut()
                        .find(|entry| entry.uid == uid)
                        && !entry.has_seen()
                    {
                        entry.keywords.push("$seen".to_owned());
                    }
                }
            }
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
                | State::AwaitingSubscribedMailboxes(..)
                | State::AwaitingMailbox(..)
                | State::AwaitingFetch { .. }
                | State::AwaitingRefresh(_)
                | State::AwaitingMailboxMutation(..)
                | State::AwaitingStore { .. }
                | State::AwaitingCopy { .. }
                | State::AwaitingMove { .. }
                | State::AwaitingExpunge { .. }
                | State::AwaitingAppend { .. }
                | State::AwaitingSearch { .. }
                | State::AwaitingTls
                | State::Closed => self.read_command(),
            }
        }
        true
    }

    fn announce_literal(&mut self, mode: LiteralMode, length: u32) {
        let is_append = is_append_command(self.fragmentizer.message_bytes());
        if is_append && !self.authenticated {
            self.skip_literal("BAD Command not valid before authentication");
            return;
        }
        let limit = if is_append {
            self.max_message_size
        } else {
            MAX_COMMAND_SIZE
        };
        let fits = !self.fragmentizer.is_max_message_size_exceeded() && length <= limit;
        match (mode, fits) {
            (LiteralMode::Sync, true) => self.reply("+ Ready for literal data".to_owned()),
            (LiteralMode::Sync, false) if is_append => {
                self.skip_literal("NO [TOOBIG] Message exceeds maximum size");
            }
            (LiteralMode::Sync, false) => self.skip_literal("BAD Literal too large"),
            // Non-synchronizing literals are not advertised; their data
            // follows at once and the size limit ends the command.
            (LiteralMode::NonSync, _) => {}
        }
    }

    fn skip_literal(&mut self, status_and_text: &str) {
        let tag = self
            .fragmentizer
            .decode_tag()
            .map_or_else(|| "*".to_owned(), |tag| tag.inner().to_owned());
        // The client waits for a continuation that never comes, so
        // the literal it announced will not arrive.
        self.fragmentizer.skip_message();
        self.reply(format!("{tag} {status_and_text}"));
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
        let bytes = self.fragmentizer.message_bytes();
        let decoded = if self.fragmentizer.is_max_message_size_exceeded() {
            Err("Command too long")
        } else {
            match CommandCodec::default().decode_static(bytes) {
                Ok((b"", command)) => {
                    if !matches!(command.body, CommandBody::Append { .. })
                        && bytes.len() > MAX_COMMAND_SIZE as usize
                    {
                        Err("Command too long")
                    } else {
                        Ok(command)
                    }
                }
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
            CommandBody::StartTLS => self.start_tls(tag),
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
            CommandBody::Create { mailbox } => self.execute_create(tag, &mailbox),
            CommandBody::Delete { mailbox } => self.execute_delete(tag, &mailbox),
            CommandBody::Rename { from, to } => self.execute_rename(tag, &from, &to),
            CommandBody::Subscribe { mailbox } => self.execute_subscribe(tag, &mailbox, true),
            CommandBody::Unsubscribe { mailbox } => self.execute_subscribe(tag, &mailbox, false),
            CommandBody::Append {
                mailbox,
                flags,
                date,
                message,
            } => self.execute_append(tag, &mailbox, &flags, date, message),
            CommandBody::Check => self.execute_check(tag),
            CommandBody::Close => self.execute_close(tag),
            CommandBody::Expunge => self.execute_expunge(tag, None),
            CommandBody::ExpungeUid { sequence_set } => {
                self.execute_expunge(tag, Some(&sequence_set));
            }
            CommandBody::Search {
                charset,
                criteria,
                uid,
            } => self.execute_search(tag, charset.as_ref(), criteria.as_ref(), uid),
            CommandBody::Fetch {
                sequence_set,
                macro_or_item_names,
                uid,
                ..
            } => self.execute_fetch(tag, &sequence_set, macro_or_item_names, uid),
            CommandBody::Store {
                sequence_set,
                kind,
                response,
                flags,
                uid,
                ..
            } => self.execute_store(tag, &sequence_set, kind, response, &flags, uid),
            CommandBody::Copy {
                sequence_set,
                mailbox,
                uid,
            } => self.execute_transfer(tag, &sequence_set, &mailbox, uid, false),
            CommandBody::Move {
                sequence_set,
                mailbox,
                uid,
            } => self.execute_transfer(tag, &sequence_set, &mailbox, uid, true),
            CommandBody::Unselect
            | CommandBody::Sort { .. }
            | CommandBody::Thread { .. }
            | CommandBody::Enable { .. }
            | CommandBody::Compress { .. }
            | CommandBody::GetQuota { .. }
            | CommandBody::GetQuotaRoot { .. }
            | CommandBody::SetQuota { .. } => self.execute_unsupported(tag),
        }
    }

    fn start_tls(&mut self, tag: &str) {
        if self.secured || self.authenticated {
            self.reply(format!("{tag} BAD STARTTLS unavailable"));
        } else {
            self.reply(format!("{tag} OK Begin TLS negotiation"));
            self.state = State::AwaitingTls;
            self.events.push_back(Event::StartTls);
        }
    }

    fn execute_capability(&mut self, tag: &str) {
        self.reply(format!("* CAPABILITY {}", self.capabilities()));
        self.reply(format!("{tag} OK CAPABILITY completed"));
    }

    fn execute_logout(&mut self, tag: &str) {
        self.reply("* BYE Logging out".to_owned());
        self.reply(format!("{tag} OK LOGOUT completed"));
        self.close();
    }

    fn execute_login(&mut self, tag: &str, username: &AString<'_>, password: &AString<'_>) {
        if !self.secured {
            self.reply(format!("{tag} NO [PRIVACYREQUIRED] TLS required"));
        } else if self.require(tag, Access::NotAuthenticated) {
            self.login(tag, username, password);
        }
    }

    fn execute_authenticate(
        &mut self,
        tag: &str,
        mechanism: &AuthMechanism<'_>,
        initial_response: Option<Vec<u8>>,
    ) {
        if !self.secured {
            self.reply(format!("{tag} NO [PRIVACYREQUIRED] TLS required"));
        } else if self.require(tag, Access::NotAuthenticated) {
            self.start_authenticate(tag, mechanism, initial_response);
        }
    }

    fn execute_check(&mut self, tag: &str) {
        if self.require(tag, Access::Selected) {
            self.reply(format!("{tag} OK CHECK completed"));
        }
    }

    fn execute_close(&mut self, tag: &str) {
        if !self.require(tag, Access::Selected) {
            return;
        }
        let Some(selected) = &self.selected else {
            return;
        };
        if selected.read_only {
            self.selected = None;
            self.reply(format!("{tag} OK CLOSE completed"));
            return;
        }
        let mailbox_id = selected.snapshot.id.clone();
        self.state = State::AwaitingExpunge {
            tag: tag.to_owned(),
            silent_close: true,
        };
        self.events.push_back(Event::ExpungeMailbox(ExpungeRequest {
            mailbox_id,
            uids: None,
        }));
    }

    fn execute_expunge(&mut self, tag: &str, uid_set: Option<&SequenceSet>) {
        if !self.require(tag, Access::Selected) {
            return;
        }
        let Some(selected) = &self.selected else {
            return;
        };
        if selected.read_only {
            self.reply(format!("{tag} NO [READ-ONLY] Mailbox is read-only"));
            return;
        }
        let uids = uid_set.map(|set| {
            selected
                .snapshot
                .resolve(set, true)
                .into_iter()
                .map(|target| target.message.uid)
                .collect()
        });
        let mailbox_id = selected.snapshot.id.clone();
        self.state = State::AwaitingExpunge {
            tag: tag.to_owned(),
            silent_close: false,
        };
        self.events
            .push_back(Event::ExpungeMailbox(ExpungeRequest { mailbox_id, uids }));
    }

    fn execute_create(&mut self, tag: &str, mailbox: &Mailbox<'_>) {
        if !self.require(tag, Access::Authenticated) {
            return;
        }
        let Some(name) = mailbox::name(mailbox) else {
            self.reply(format!("{tag} NO Invalid mailbox name"));
            return;
        };
        self.state = State::AwaitingMailboxMutation(tag.to_owned(), MailboxMutationKind::Create);
        self.events.push_back(Event::CreateMailbox(name));
    }

    fn execute_delete(&mut self, tag: &str, mailbox: &Mailbox<'_>) {
        if !self.require(tag, Access::Authenticated) {
            return;
        }
        let Some(name) = mailbox::name(mailbox) else {
            self.reply(format!("{tag} NO [NONEXISTENT] No such mailbox"));
            return;
        };
        self.state = State::AwaitingMailboxMutation(
            tag.to_owned(),
            MailboxMutationKind::Delete(name.clone()),
        );
        self.events.push_back(Event::DeleteMailbox(name));
    }

    fn execute_rename(&mut self, tag: &str, from: &Mailbox<'_>, to: &Mailbox<'_>) {
        if !self.require(tag, Access::Authenticated) {
            return;
        }
        let Some(from_name) = mailbox::name(from) else {
            self.reply(format!("{tag} NO [NONEXISTENT] No such mailbox"));
            return;
        };
        let Some(to_name) = mailbox::name(to) else {
            self.reply(format!("{tag} NO Invalid mailbox name"));
            return;
        };
        self.state = State::AwaitingMailboxMutation(
            tag.to_owned(),
            MailboxMutationKind::Rename {
                from: from_name.clone(),
                to: to_name.clone(),
            },
        );
        self.events.push_back(Event::RenameMailbox {
            from: from_name,
            to: to_name,
        });
    }

    fn execute_subscribe(&mut self, tag: &str, mailbox: &Mailbox<'_>, subscribed: bool) {
        if !self.require(tag, Access::Authenticated) {
            return;
        }
        let Some(name) = mailbox::name(mailbox) else {
            self.reply(format!("{tag} NO Invalid mailbox name"));
            return;
        };
        let kind = if subscribed {
            MailboxMutationKind::Subscribe
        } else {
            MailboxMutationKind::Unsubscribe
        };
        self.state = State::AwaitingMailboxMutation(tag.to_owned(), kind);
        self.events
            .push_back(Event::SubscribeMailbox { name, subscribed });
    }

    fn execute_append(
        &mut self,
        tag: &str,
        mailbox: &Mailbox<'_>,
        flags: &[Flag<'_>],
        date: Option<DateTime>,
        message: LiteralOrLiteral8<'_>,
    ) {
        if !self.require(tag, Access::Authenticated) {
            return;
        }
        let Some(mailbox_name) = mailbox::name(mailbox) else {
            self.reply(format!("{tag} NO [TRYCREATE] No such mailbox"));
            return;
        };
        let bytes = match message {
            LiteralOrLiteral8::Literal(literal) => literal.as_ref().to_vec(),
            LiteralOrLiteral8::Literal8(literal8) => literal8.data.into_owned(),
        };
        if bytes.len() > self.max_message_size as usize {
            self.reply(format!("{tag} NO [TOOBIG] Message exceeds maximum size"));
            return;
        }
        let (deleted, keywords) = mailbox::parse_flags(flags);
        let received_at = date.map(|dt| dt.as_ref().timestamp());
        self.state = State::AwaitingAppend {
            tag: tag.to_owned(),
            mailbox_name: mailbox_name.clone(),
        };
        self.events.push_back(Event::AppendMessage(AppendRequest {
            mailbox_name,
            received_at,
            deleted,
            keywords,
            message: bytes,
        }));
    }

    fn execute_store(
        &mut self,
        tag: &str,
        sequence_set: &SequenceSet,
        kind: StoreType,
        response: StoreResponse,
        flags: &[Flag<'_>],
        uid: bool,
    ) {
        if !self.require(tag, Access::Selected) {
            return;
        }
        let Some(selected) = &self.selected else {
            return;
        };
        if selected.read_only {
            self.reply(format!("{tag} NO [READ-ONLY] Mailbox is read-only"));
            return;
        }
        let uids: Vec<Uid> = selected
            .snapshot
            .resolve(sequence_set, uid)
            .into_iter()
            .map(|target| target.message.uid)
            .collect();
        if uids.is_empty() {
            self.reply(format!("{tag} OK STORE completed"));
            return;
        }
        let (deleted, keywords) = mailbox::parse_flags(flags);
        let mode = match kind {
            StoreType::Replace => FlagUpdateMode::Replace,
            StoreType::Add => FlagUpdateMode::Add,
            StoreType::Remove => FlagUpdateMode::Remove,
        };
        let silent = matches!(response, StoreResponse::Silent);
        let mailbox_id = selected.snapshot.id.clone();
        self.state = State::AwaitingStore {
            tag: tag.to_owned(),
            uid,
            silent,
        };
        self.events.push_back(Event::StoreFlags(StoreRequest {
            mailbox_id,
            uids,
            mode,
            deleted,
            keywords,
        }));
    }

    fn execute_transfer(
        &mut self,
        tag: &str,
        sequence_set: &SequenceSet,
        mailbox: &Mailbox<'_>,
        uid: bool,
        is_move: bool,
    ) {
        if !self.require(tag, Access::Selected) {
            return;
        }
        let Some(selected) = &self.selected else {
            return;
        };
        if is_move && selected.read_only {
            self.reply(format!("{tag} NO [READ-ONLY] Mailbox is read-only"));
            return;
        }
        let Some(destination_name) = mailbox::name(mailbox) else {
            self.reply(format!("{tag} NO [TRYCREATE] No such mailbox"));
            return;
        };
        let uids: Vec<Uid> = selected
            .snapshot
            .resolve(sequence_set, uid)
            .into_iter()
            .map(|target| target.message.uid)
            .collect();
        let request = TransferRequest {
            source_mailbox_id: selected.snapshot.id.clone(),
            destination_name: destination_name.clone(),
            uids,
        };
        if is_move {
            self.state = State::AwaitingMove {
                tag: tag.to_owned(),
                destination_name,
            };
            self.events.push_back(Event::MoveMessages(request));
        } else {
            self.state = State::AwaitingCopy {
                tag: tag.to_owned(),
                destination_name,
            };
            self.events.push_back(Event::CopyMessages(request));
        }
    }

    fn execute_search(
        &mut self,
        tag: &str,
        charset: Option<&Charset<'_>>,
        criteria: &[SearchKey<'_>],
        uid: bool,
    ) {
        if !self.require(tag, Access::Selected) {
            return;
        }
        if let Some(charset) = charset
            && !charset.as_ref().eq_ignore_ascii_case("US-ASCII")
            && !charset.as_ref().eq_ignore_ascii_case("UTF-8")
        {
            self.reply(format!(
                "{tag} NO [BADCHARSET (US-ASCII UTF-8)] Unsupported charset"
            ));
            return;
        }
        let Some(selected) = &self.selected else {
            return;
        };
        let Ok(compiled) = search::compile_search(&selected.snapshot, criteria) else {
            self.reply(format!("{tag} NO [CANNOT] Unsupported search criteria"));
            return;
        };
        if selected.snapshot.messages.is_empty() {
            self.reply("* SEARCH".to_owned());
            self.reply(format!("{tag} OK SEARCH completed"));
            return;
        }
        let mailbox_id = selected.snapshot.id.clone();
        self.state = State::AwaitingSearch {
            tag: tag.to_owned(),
            uid,
        };
        self.events.push_back(Event::SearchMailbox(SearchRequest {
            mailbox_id,
            criteria: compiled,
        }));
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
        if command == "LSUB" {
            self.state = State::AwaitingSubscribedMailboxes(tag.to_owned(), pattern);
            self.events.push_back(Event::ListSubscribedMailboxes);
        } else {
            self.state = State::AwaitingMailboxes(tag.to_owned(), pattern);
            self.events.push_back(Event::ListMailboxes);
        }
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
        let flags = mailbox::mailbox_flags(&snapshot);
        self.reply(format!("* FLAGS ({flags})"));
        self.reply(format!("* {exists} EXISTS"));
        self.reply("* 0 RECENT".to_owned());
        if let Some(first_unseen) = snapshot
            .messages
            .iter()
            .position(|message| !message.has_seen())
        {
            self.reply(format!(
                "* OK [UNSEEN {}] First unseen message",
                first_unseen + 1
            ));
        }
        if read_only {
            self.reply("* OK [PERMANENTFLAGS ()] Read-only mailbox".to_owned());
        } else {
            self.reply(format!(
                "* OK [PERMANENTFLAGS ({PERMANENT_FLAGS})] Flags permitted"
            ));
        }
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
        self.selected = Some(Selected {
            snapshot,
            name,
            read_only,
        });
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
        let mut messages = selected.snapshot.resolve(sequence_set, uid);
        for target in &mut messages {
            target.needs_content = items.needs_content(target);
        }
        if messages.is_empty() {
            self.reply(format!("{tag} OK FETCH completed"));
            return;
        }
        let mark_seen_uids = if !selected.read_only && items.marks_seen() {
            messages
                .iter()
                .filter(|target| !target.message.has_seen())
                .map(|target| target.message.uid)
                .collect()
        } else {
            Vec::new()
        };
        let request = FetchRequest {
            mailbox_id: selected.snapshot.id.clone(),
            messages,
            mark_seen_uids: mark_seen_uids.clone(),
        };
        self.state = State::AwaitingFetch {
            tag: tag.to_owned(),
            items,
            mark_seen_uids,
        };
        self.events.push_back(Event::Fetch(request));
    }
}

impl MailboxMutationKind {
    fn command_name(&self) -> &'static str {
        match self {
            Self::Create => "CREATE",
            Self::Delete(_) => "DELETE",
            Self::Rename { .. } => "RENAME",
            Self::Subscribe => "SUBSCRIBE",
            Self::Unsubscribe => "UNSUBSCRIBE",
        }
    }
}

fn is_append_command(bytes: &[u8]) -> bool {
    let line = bytes.split(|&byte| byte == b'\n').next().unwrap_or(bytes);
    let mut parts = line
        .split(|&byte| byte == b' ')
        .filter(|part| !part.is_empty());
    let _tag = parts.next();
    parts
        .next()
        .is_some_and(|command| command.eq_ignore_ascii_case(b"APPEND"))
}

#[cfg(test)]
mod tests;
