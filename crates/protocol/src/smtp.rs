//! The inbound and Submission SMTP session, as a state machine that does no I/O.
//!
//! The host feeds the bytes it reads to [`Session::receive`], then takes
//! [`Event`]s from [`Session::next_event`] until it returns `None`. Replies
//! are written to the client; recipient checks and stored messages are
//! answered with [`Session::recipient_checked`] and [`Session::message_stored`],
//! and the session waits for those answers before reading further input.
//! After [`Event::StartTls`] the host negotiates TLS and calls
//! [`Session::tls_started`] before passing on any decrypted bytes.

use std::{collections::VecDeque, fmt, mem, net::IpAddr, str::FromStr};

mod submission;

use haku_core::{
    email_address::EmailAddress,
    submission::{SubmissionRejection, add_recipient, validate_sender},
};
use smtp_proto::{Request, request::receiver::DataReceiver};
pub use submission::{AuthPayload, EnvelopeRefusal, SubmissionAuthentication};

/// Longest command line accepted, including CRLF.
///
/// RFC 5321 section 4.5.3.1.4 sets 512 octets and lets extensions raise it;
/// this matches the line limit of the `smtp-proto` receiver.
pub const MAX_COMMAND_LINE_LENGTH: usize = 4096;

/// Maximum length of a domain name in SMTP commands and trace headers (RFC 5321 section 4.5.3.1.2).
const MAX_DOMAIN_LEN: usize = 255;

/// Recipients accepted per inbound transaction (RFC 5321 §4.5.3.1.8).
pub const MAX_RECIPIENTS: usize = 100;

/// The SMTP transmission protocol recorded in the `Received` header's `with` clause (RFC 3848).
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum TransmissionProtocol {
    /// `HELO` over a plain connection.
    Smtp,
    /// `HELO` after `STARTTLS`.
    Smtps,
    /// `EHLO` over a plain connection.
    Esmtp,
    /// `EHLO` after `STARTTLS`.
    Esmtps,
    /// Authenticated SMTP Submission over TLS.
    Esmtpsa,
}

/// The text is not a supported SMTP transmission protocol name.
#[derive(Debug, thiserror::Error)]
#[error("invalid SMTP transmission protocol")]
pub struct InvalidTransmissionProtocol;

impl TransmissionProtocol {
    /// Returns the RFC 3848 protocol token for the `Received` header's `with` clause.
    #[must_use]
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Smtp => "SMTP",
            Self::Smtps => "SMTPS",
            Self::Esmtp => "ESMTP",
            Self::Esmtps => "ESMTPS",
            Self::Esmtpsa => "ESMTPSA",
        }
    }
}

impl fmt::Display for TransmissionProtocol {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter.write_str(self.as_str())
    }
}

impl FromStr for TransmissionProtocol {
    type Err = InvalidTransmissionProtocol;

    fn from_str(value: &str) -> Result<Self, Self::Err> {
        match value {
            "SMTP" => Ok(Self::Smtp),
            "SMTPS" => Ok(Self::Smtps),
            "ESMTP" => Ok(Self::Esmtp),
            "ESMTPS" => Ok(Self::Esmtps),
            "ESMTPSA" => Ok(Self::Esmtpsa),
            _ => Err(InvalidTransmissionProtocol),
        }
    }
}

/// Formats Edge's `Received` trace header per RFC 5321 section 4.4, ending in CRLF.
#[must_use]
pub fn received_header(
    helo: &str,
    peer_ip: IpAddr,
    received_by: &str,
    protocol: TransmissionProtocol,
    received_at: i64,
) -> String {
    let helo = sanitize_domain(helo);
    let received_by = sanitize_domain(received_by);
    let peer_literal = format_address_literal(peer_ip);
    let date = mail_parser::DateTime::from_timestamp(received_at).to_rfc822();
    format!("Received: from {helo} ({peer_literal}) by {received_by} with {protocol}; {date}\r\n")
}

/// Keeps only characters valid in a domain name or address literal so header syntax cannot break.
fn sanitize_domain(value: &str) -> String {
    let sanitized: String = value
        .chars()
        .filter(|character| {
            character.is_ascii_alphanumeric()
                || matches!(character, '.' | '-' | '_' | '[' | ']' | ':')
        })
        .take(MAX_DOMAIN_LEN)
        .collect();
    if sanitized.is_empty() {
        "unknown".to_owned()
    } else {
        sanitized
    }
}

/// Formats a client IP address as an RFC 5321 section 4.1.3 address literal.
fn format_address_literal(ip: IpAddr) -> String {
    match ip.to_canonical() {
        IpAddr::V4(address) => format!("[{address}]"),
        IpAddr::V6(address) => format!("[IPv6:{address}]"),
    }
}

/// Settings fixed for the life of a session.
#[derive(Clone, Debug)]
pub struct SessionConfig {
    /// The name Edge announces in its greeting and EHLO reply.
    pub hostname: String,
    /// Largest message accepted, in octets after dot unstuffing.
    pub max_message_size: u64,
}

/// Something the host must act on.
#[derive(Clone, Eq, PartialEq)]
pub enum Event {
    /// Bytes to write to the client.
    Reply(Vec<u8>),
    /// The session waits for [`Session::recipient_checked`] about this address.
    CheckRecipient(EmailAddress),
    /// A TLS-protected Submission client presented SASL PLAIN credentials.
    Authenticate(AuthPayload),
    /// A message for these recipients begins; its data follows.
    MessageStarted {
        /// The domain the client gave in `EHLO` or `HELO`.
        helo: String,
        /// The `MAIL FROM` address, empty for the null reverse-path.
        mail_from: String,
        /// The recipients accepted in this transaction.
        recipients: Vec<EmailAddress>,
        /// The SMTP transmission protocol for this connection (RFC 3848).
        protocol: TransmissionProtocol,
    },
    /// The next part of the message, unstuffed.
    MessageData(Vec<u8>),
    /// The message is complete; the session waits for [`Session::message_stored`].
    MessageEnded,
    /// The message grew over the size limit and must not be stored.
    MessageAborted,
    /// An authenticated Submission client's envelope was refused before the message data.
    ///
    /// The refusing reply is a separate event; this one is for the host to record.
    SubmissionRefused(EnvelopeRefusal),
    /// The host negotiates TLS after writing earlier replies, then calls [`Session::tls_started`].
    StartTls,
    /// The host closes the connection after writing earlier replies.
    Close,
}

impl fmt::Debug for Event {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Reply(reply) => formatter
                .debug_tuple("Reply")
                .field(&String::from_utf8_lossy(reply))
                .finish(),
            Self::CheckRecipient(_) => formatter.write_str("CheckRecipient([redacted])"),
            Self::Authenticate(_) => formatter.write_str("Authenticate([redacted])"),
            Self::MessageStarted {
                recipients,
                protocol,
                ..
            } => formatter
                .debug_struct("MessageStarted")
                .field("recipient_count", &recipients.len())
                .field("protocol", protocol)
                .finish_non_exhaustive(),
            Self::MessageData(bytes) => formatter
                .debug_struct("MessageData")
                .field("size", &bytes.len())
                .finish(),
            Self::MessageEnded => formatter.write_str("MessageEnded"),
            Self::MessageAborted => formatter.write_str("MessageAborted"),
            Self::SubmissionRefused(refusal) => formatter
                .debug_tuple("SubmissionRefused")
                .field(refusal)
                .finish(),
            Self::StartTls => formatter.write_str("StartTls"),
            Self::Close => formatter.write_str("Close"),
        }
    }
}

/// The outcome of checking one recipient address.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum RecipientStatus {
    /// A mail account of a routed domain.
    Accepted,
    /// The domain is routed here but has no such mail account.
    UnknownMailAccount,
    /// The domain is not routed here, so accepting would relay.
    RelayDenied,
    /// The check could not be completed; the client should retry.
    Unavailable,
}

/// One inbound SMTP or Submission connection.
pub struct Session {
    config: SessionConfig,
    input: Vec<u8>,
    events: VecDeque<Event>,
    state: State,
    greeted: bool,
    extended: bool,
    secured: bool,
    mode: Mode,
    helo: String,
    mail_from: String,
    transaction: Option<Vec<EmailAddress>>,
}

impl fmt::Debug for Session {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter
            .debug_struct("Session")
            .field("secured", &self.secured)
            .field("submission", &self.is_submission())
            .finish_non_exhaustive()
    }
}

enum Mode {
    Inbound,
    Submission { mail_account: Option<EmailAddress> },
}

#[derive(Debug)]
enum State {
    Command,
    AwaitingRecipient(EmailAddress),
    Data(Data),
    AwaitingStorage,
    AuthChallenge,
    AwaitingAuthentication,
    AwaitingTls,
    Closed,
}

struct Data {
    receiver: DataReceiver,
    size: u64,
    oversized: bool,
}

impl std::fmt::Debug for Data {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        formatter
            .debug_struct("Data")
            .field("size", &self.size)
            .field("oversized", &self.oversized)
            .finish_non_exhaustive()
    }
}

impl Session {
    /// Starts a session that has not yet greeted the client.
    #[must_use]
    pub fn new(config: SessionConfig) -> Self {
        Self {
            config,
            input: Vec::new(),
            events: VecDeque::new(),
            state: State::Command,
            greeted: false,
            extended: false,
            secured: false,
            mode: Mode::Inbound,
            helo: String::new(),
            mail_from: String::new(),
            transaction: None,
        }
    }

    /// Returns the `220` greeting to write when the connection opens.
    #[must_use]
    pub fn greeting(&self) -> String {
        format!("220 {} ESMTP Haku\r\n", self.config.hostname)
    }

    /// Adds bytes read from the client.
    pub fn receive(&mut self, bytes: &[u8]) {
        self.input.extend_from_slice(bytes);
    }

    /// Returns the next event, or `None` when the session needs more input or an answer.
    pub fn next_event(&mut self) -> Option<Event> {
        loop {
            if let Some(event) = self.events.pop_front() {
                return Some(event);
            }
            let progressed = match &mut self.state {
                State::Command | State::AuthChallenge => self.read_command(),
                State::Data(_) => self.read_data(),
                State::AwaitingRecipient(_)
                | State::AwaitingAuthentication
                | State::AwaitingStorage
                | State::AwaitingTls
                | State::Closed => false,
            };
            if !progressed {
                return None;
            }
        }
    }

    /// Answers the pending [`Event::CheckRecipient`]; ignored when none is pending.
    pub fn recipient_checked(&mut self, status: RecipientStatus) {
        let State::AwaitingRecipient(address) = mem::replace(&mut self.state, State::Command)
        else {
            return;
        };
        let reply = match status {
            RecipientStatus::Accepted => {
                if let Some(recipients) = &mut self.transaction {
                    recipients.push(address);
                }
                "250 2.1.5 Recipient OK"
            }
            RecipientStatus::UnknownMailAccount => "550 5.1.1 No such mail account",
            RecipientStatus::RelayDenied => "550 5.7.1 Relaying denied",
            RecipientStatus::Unavailable => "451 4.4.3 Recipient check failed, try again later",
        };
        self.reply(reply);
    }

    /// Resets the session once TLS is in place after [`Event::StartTls`]; ignored otherwise.
    ///
    /// The client must greet again (RFC 3207 section 4.2), and plaintext sent
    /// after `STARTTLS` is discarded so it cannot be injected into the TLS session.
    pub fn tls_started(&mut self) {
        if !matches!(self.state, State::AwaitingTls) {
            return;
        }
        self.state = State::Command;
        self.input.clear();
        self.greeted = false;
        self.extended = false;
        self.secured = true;
        self.transaction = None;
    }

    /// Answers the pending [`Event::MessageEnded`]; ignored when none is pending.
    ///
    /// `250` is sent only when the message is durably stored for every recipient.
    pub fn message_stored(&mut self, stored: bool) {
        if self.is_submission() || !matches!(self.state, State::AwaitingStorage) {
            return;
        }
        self.state = State::Command;
        self.transaction = None;
        self.reply(if stored {
            "250 2.0.0 Message stored"
        } else {
            "451 4.3.0 Message not stored, try again later"
        });
    }

    fn reply(&mut self, text: &str) {
        self.events
            .push_back(Event::Reply(format!("{text}\r\n").into_bytes()));
    }

    fn read_command(&mut self) -> bool {
        let Some(end) = self.input.iter().position(|&byte| byte == b'\n') else {
            if self.input.len() > MAX_COMMAND_LINE_LENGTH {
                self.input.clear();
                self.reply("500 5.5.2 Line too long");
                self.close();
                return true;
            }
            return false;
        };
        let line: Vec<u8> = self.input.drain(..=end).collect();
        if matches!(self.state, State::AuthChallenge) {
            if let Some(response) = line.strip_suffix(b"\r\n")
                && line.len() <= MAX_COMMAND_LINE_LENGTH
                && let Ok(response) = String::from_utf8(response.to_vec())
            {
                self.auth_response(response);
            } else {
                self.state = State::Command;
                self.reply("501 5.5.2 Invalid AUTH response");
            }
        } else if line.len() > MAX_COMMAND_LINE_LENGTH {
            self.reply("500 5.5.2 Line too long");
        } else if !line.ends_with(b"\r\n") {
            // A bare LF can end a command in some servers and not others,
            // which SMTP smuggling exploits.
            self.reply("500 5.5.2 Command lines must end with CRLF");
        } else {
            self.command(&line);
        }
        true
    }

    fn command(&mut self, line: &[u8]) {
        let request = match Request::parse(&mut line.iter()) {
            Ok(request) => request,
            Err(smtp_proto::Error::UnknownCommand) => {
                return self.reply("500 5.5.1 Unknown command");
            }
            Err(
                smtp_proto::Error::InvalidSenderAddress
                | smtp_proto::Error::InvalidRecipientAddress,
            ) => return self.refuse(SubmissionRejection::InvalidAddress),
            Err(
                smtp_proto::Error::NeedsMoreData { .. }
                | smtp_proto::Error::SyntaxError { .. }
                | smtp_proto::Error::InvalidParameter { .. }
                | smtp_proto::Error::UnsupportedParameter { .. }
                | smtp_proto::Error::ResponseTooLong
                | smtp_proto::Error::InvalidResponse { .. },
            ) => return self.reply("501 5.5.4 Syntax error"),
        };
        match request {
            Request::Ehlo { host } => self.ehlo(&host),
            Request::Helo { host } => {
                self.greeted = true;
                self.extended = false;
                self.helo = host.into_owned();
                self.transaction = None;
                let reply = format!("250 {}", self.config.hostname);
                self.reply(&reply);
            }
            Request::Auth {
                mechanism,
                initial_response,
            } => self.auth(mechanism, &initial_response),
            Request::Mail { from } => {
                if self.is_submission()
                    && (from.flags & !(smtp_proto::MAIL_BODY_7BIT | smtp_proto::MAIL_BODY_8BITMIME)
                        != 0
                        || from.hold_for != 0
                        || from.hold_until != 0
                        || from.env_id.is_some()
                        || from.auth.is_some()
                        || from.trans_id.is_some()
                        || from.solicit.is_some()
                        || from.mtrk.is_some()
                        || from.mt_priority != 0
                        || from.by != 0)
                {
                    return self.refuse_envelope(
                        "555 5.5.4 Unsupported MAIL parameter",
                        EnvelopeRefusal::UnsupportedParameter,
                    );
                }
                self.mail(u64::try_from(from.size).unwrap_or(u64::MAX), &from.address);
            }
            Request::Rcpt { to } => {
                if self.is_submission() && (to.flags != 0 || to.orcpt.is_some() || to.rrvs != 0) {
                    return self.refuse_envelope(
                        "555 5.5.4 Unsupported RCPT parameter",
                        EnvelopeRefusal::UnsupportedParameter,
                    );
                }
                self.rcpt(&to.address);
            }

            Request::Data => self.data(),
            Request::Rset => {
                self.transaction = None;
                self.reply("250 2.0.0 OK");
            }
            Request::Noop { .. } => self.reply("250 2.0.0 OK"),
            Request::Vrfy { .. } => self.reply("252 2.5.0 Cannot verify, send the message"),
            Request::Quit => {
                self.reply("221 2.0.0 Bye");
                self.close();
            }
            Request::Lhlo { .. }
            | Request::Bdat { .. }
            | Request::Expn { .. }
            | Request::Help { .. }
            | Request::Etrn { .. }
            | Request::Atrn { .. }
            | Request::Burl { .. } => self.reply("502 5.5.1 Command not implemented"),
            Request::StartTls => self.start_tls(),
        }
    }

    fn ehlo(&mut self, host: &str) {
        self.greeted = true;
        self.extended = true;
        host.clone_into(&mut self.helo);
        self.transaction = None;
        let starttls = if self.secured { "" } else { "250-STARTTLS\r\n" };
        let auth = if self.secured && matches!(self.mode, Mode::Submission { mail_account: None }) {
            "250-AUTH PLAIN\r\n"
        } else {
            ""
        };
        let reply = format!(
            "250-{}\r\n250-SIZE {}\r\n250-8BITMIME\r\n{starttls}{auth}250 ENHANCEDSTATUSCODES",
            self.config.hostname, self.config.max_message_size
        );
        self.reply(&reply);
    }

    fn start_tls(&mut self) {
        if self.secured {
            self.reply("503 5.5.1 TLS already started");
        } else if !self.greeted {
            self.reply("503 5.5.1 Send EHLO first");
        } else {
            self.reply("220 2.0.0 Ready to start TLS");
            self.state = State::AwaitingTls;
            self.events.push_back(Event::StartTls);
        }
    }

    fn mail(&mut self, declared_size: u64, from: &str) {
        if !self.greeted {
            self.reply("503 5.5.1 Send EHLO or HELO first");
        } else if self.transaction.is_some() {
            self.reply("503 5.5.1 Sender already given");
        } else if declared_size > self.config.max_message_size {
            self.refuse(SubmissionRejection::TooLarge);
        } else {
            if let Mode::Submission { mail_account } = &self.mode {
                let Some(mail_account) = mail_account else {
                    return self.reply("530 5.7.0 Authentication required");
                };
                if let Err(reason) = validate_sender(from, mail_account) {
                    return self.refuse(reason);
                }
            }
            self.transaction = Some(Vec::new());
            from.clone_into(&mut self.mail_from);
            self.reply("250 2.1.0 Sender OK");
        }
    }

    fn rcpt(&mut self, address: &str) {
        let Some(recipients) = &mut self.transaction else {
            return self.reply("503 5.5.1 Send MAIL first");
        };
        if matches!(self.mode, Mode::Submission { .. }) {
            return match add_recipient(recipients, address) {
                Ok(()) => self.reply("250 2.1.5 Recipient OK"),
                Err(reason) => self.refuse(reason),
            };
        }
        if recipients.len() >= MAX_RECIPIENTS {
            return self.reply("452 4.5.3 Too many recipients");
        }
        match address.parse::<EmailAddress>() {
            Ok(address) => {
                self.events
                    .push_back(Event::CheckRecipient(address.clone()));
                self.state = State::AwaitingRecipient(address);
            }
            Err(_invalid_address) => self.reply("501 5.1.3 Invalid recipient address"),
        }
    }

    fn data(&mut self) {
        match &self.transaction {
            None => self.reply("503 5.5.1 Send MAIL first"),
            Some(recipients) if self.is_submission() && recipients.is_empty() => {
                self.refuse(SubmissionRejection::NoRecipients);
            }
            Some(recipients) if recipients.is_empty() => {
                self.reply("554 5.5.1 No valid recipients");
            }
            Some(recipients) => {
                let recipients = recipients.clone();
                let protocol = self.protocol();
                self.reply("354 Start mail input; end with <CRLF>.<CRLF>");
                self.events.push_back(Event::MessageStarted {
                    helo: self.helo.clone(),
                    mail_from: self.mail_from.clone(),
                    recipients,
                    protocol,
                });
                self.state = State::Data(Data {
                    receiver: DataReceiver::new(),
                    size: 0,
                    oversized: false,
                });
            }
        }
    }

    fn read_data(&mut self) -> bool {
        let State::Data(data) = &mut self.state else {
            return false;
        };
        if self.input.is_empty() {
            return false;
        }
        let mut chunk = Vec::new();
        let mut bytes = self.input.iter();
        let ended = data.receiver.ingest(&mut bytes, &mut chunk);
        let consumed = self.input.len() - bytes.as_slice().len();
        self.input.drain(..consumed);

        if !data.oversized {
            data.size = data
                .size
                .saturating_add(u64::try_from(chunk.len()).unwrap_or(u64::MAX));
            if data.size > self.config.max_message_size {
                data.oversized = true;
                self.events.push_back(Event::MessageAborted);
            } else if !chunk.is_empty() {
                self.events.push_back(Event::MessageData(chunk));
            }
        }
        if ended {
            if data.oversized {
                self.state = State::Command;
                self.transaction = None;
                self.reply("552 5.3.4 Message exceeds the size limit");
            } else {
                self.state = State::AwaitingStorage;
                self.events.push_back(Event::MessageEnded);
            }
        }
        true
    }

    fn close(&mut self) {
        self.state = State::Closed;
        self.events.push_back(Event::Close);
    }

    const fn protocol(&self) -> TransmissionProtocol {
        if self.secured
            && matches!(
                self.mode,
                Mode::Submission {
                    mail_account: Some(_)
                }
            )
        {
            return TransmissionProtocol::Esmtpsa;
        }
        match (self.extended, self.secured) {
            (false, false) => TransmissionProtocol::Smtp,
            (false, true) => TransmissionProtocol::Smtps,
            (true, false) => TransmissionProtocol::Esmtp,
            (true, true) => TransmissionProtocol::Esmtps,
        }
    }
}
