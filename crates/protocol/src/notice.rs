//! The failure notice Haku stores in the sender's INBOX: an RFC 3464-style delivery report with a
//! plain-text part and a structured status part. It names the original Message and never carries
//! its body.

use std::fmt;

use haku_core::{
    delivery::{Outcome, RecipientDelivery},
    email_address::EmailAddress,
    submission::SubmissionId,
};

/// Longest piece of the original Message's headers quoted in a notice, in characters. Four bytes
/// each still fits RFC 5322's line limit of 998.
const QUOTED_LIMIT: usize = 200;

/// What one notice reports.
pub struct FailureNotice<'a> {
    /// The Submission that carried the original Message.
    pub submission_id: SubmissionId,
    /// Place of the recipient in the Submission's envelope.
    pub position: u32,
    /// The submitting Mail Account, which receives the notice.
    pub mail_account: &'a EmailAddress,
    /// The recipient Haku stopped trying.
    pub recipient: &'a EmailAddress,
    /// When the Submission was accepted, in Unix seconds.
    pub accepted_at: i64,
    /// When the notice was written, in Unix seconds.
    pub created_at: i64,
    /// The original `Message-ID`, without angle brackets.
    pub original_message_id: Option<&'a str>,
    /// The original decoded `Subject`.
    pub original_subject: Option<&'a str>,
    /// How delivery ended.
    pub delivery: &'a RecipientDelivery,
}

impl fmt::Debug for FailureNotice<'_> {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter
            .debug_struct("FailureNotice")
            .field("submission_id", &self.submission_id)
            .field("position", &self.position)
            .finish_non_exhaustive()
    }
}

/// Writes the notice. Its `Message-ID` is the same for every copy written for this Submission and
/// recipient.
#[must_use]
pub fn failure_notice(notice: &FailureNotice<'_>) -> Vec<u8> {
    let FailureNotice {
        submission_id,
        position,
        mail_account,
        ..
    } = notice;
    let domain = mail_account.domain();
    let boundary = format!("haku-notice-{submission_id}-{position}");
    let subject = if notice.delivery.outcome == Outcome::Unconfirmed {
        "Delivery unconfirmed"
    } else {
        "Delivery failed"
    };
    let date = rfc822(notice.created_at);
    let text = explanation(notice);
    let status = delivery_status(notice, domain);
    format!(
        "From: Mail Delivery System <mailer-daemon@{domain}>\r\n\
         To: <{mail_account}>\r\n\
         Subject: {subject}\r\n\
         Date: {date}\r\n\
         Message-ID: <{submission_id}.{position}.notice@{domain}>\r\n\
         Auto-Submitted: auto-replied\r\n\
         MIME-Version: 1.0\r\n\
         Content-Type: multipart/report; report-type=delivery-status;\r\n\
         \tboundary=\"{boundary}\"\r\n\
         \r\n\
         --{boundary}\r\n\
         Content-Type: text/plain; charset=utf-8\r\n\
         Content-Transfer-Encoding: 8bit\r\n\
         \r\n\
         {text}\
         --{boundary}\r\n\
         Content-Type: message/delivery-status\r\n\
         \r\n\
         {status}\
         --{boundary}--\r\n"
    )
    .into_bytes()
}

/// The part a person reads.
fn explanation(notice: &FailureNotice<'_>) -> String {
    let summary = match notice.delivery.outcome {
        Outcome::Unconfirmed => {
            "Your message may or may not have been delivered to this recipient. An attempt ended\r\n\
             without a confirmation, and Haku has stopped trying. Sending it again can produce a\r\n\
             duplicate."
        }
        Outcome::RetryExhausted => {
            "Your message was not delivered to this recipient. Haku kept trying until the retry\r\n\
             window ended."
        }
        Outcome::ConfirmedFailed => {
            "Your message was not delivered to this recipient, and Haku will not try again."
        }
        // Only a final failure or an unconfirmed ending is reported.
        Outcome::AcceptedByRemote
        | Outcome::TemporaryFailed
        | Outcome::DeferredNotReady
        | Outcome::RelaySaturated
        | Outcome::HandoffUnconfirmedRetrying => "Haku is still handling this recipient.",
    };
    let mut lines = vec![
        summary.to_owned(),
        String::new(),
        format!("Recipient: {}", notice.recipient),
    ];
    if let Some(subject) = notice.original_subject {
        lines.push(format!("Subject: {}", quoted(subject)));
    }
    if let Some(message_id) = notice.original_message_id {
        lines.push(format!("Message-ID: <{}>", token(message_id)));
    }
    lines.push(format!("Sent: {}", rfc822(notice.accepted_at)));
    let delivery = notice.delivery;
    let at = delivery
        .stage
        .as_deref()
        .map_or_else(String::new, |stage| format!(" (at {})", token(stage)));
    if let Some(reason) = &delivery.reason {
        lines.push(format!("Reason: {}{at}", token(reason)));
    }
    if let Some(reply) = server_reply(delivery) {
        lines.push(format!("Last server reply: {reply}"));
    }
    lines.push(format!("Reference: {}", notice.submission_id));
    block(&lines)
}

/// The `message/delivery-status` fields (RFC 3464 §2). `X-` fields name the original Message:
/// `Original-Envelope-Id` is reserved for an ID the sender supplied.
fn delivery_status(notice: &FailureNotice<'_>, domain: &str) -> String {
    let mut lines = vec![
        format!("Reporting-MTA: dns; {domain}"),
        format!("Arrival-Date: {}", rfc822(notice.accepted_at)),
        format!("X-Haku-Submission-ID: {}", notice.submission_id),
    ];
    if let Some(message_id) = notice.original_message_id {
        lines.push(format!(
            "X-Haku-Original-Message-ID: <{}>",
            token(message_id)
        ));
    }
    let delivery = notice.delivery;
    lines.extend([
        String::new(),
        format!("Final-Recipient: rfc822; {}", notice.recipient),
        "Action: failed".to_owned(),
        format!("Status: {}", status_code(delivery)),
        format!("X-Haku-Outcome: {}", delivery.outcome.as_str()),
    ]);
    if let Some(reply) = server_reply(delivery) {
        lines.push(format!("Diagnostic-Code: smtp; {reply}"));
    }
    if let Some(reason) = &delivery.reason {
        lines.push(format!("X-Haku-Reason: {}", token(reason)));
    }
    block(&lines)
}

/// CRLF lines followed by the blank line that ends a block of fields.
fn block(lines: &[String]) -> String {
    format!("{}\r\n\r\n", lines.join("\r\n"))
}

/// A certain failure keeps the server's `5.x.x`. Everything else is a `4.x.x`, so software does
/// not read an uncertain ending as a certain one.
fn status_code(delivery: &RecipientDelivery) -> String {
    match delivery.outcome {
        Outcome::ConfirmedFailed => match &delivery.enhanced_status {
            Some(code) if code.starts_with("5.") => token(code),
            Some(_) | None => "5.0.0".to_owned(),
        },
        Outcome::RetryExhausted => "4.4.7".to_owned(),
        Outcome::Unconfirmed
        | Outcome::AcceptedByRemote
        | Outcome::TemporaryFailed
        | Outcome::DeferredNotReady
        | Outcome::RelaySaturated
        | Outcome::HandoffUnconfirmedRetrying => "4.0.0".to_owned(),
    }
}

/// The SMTP code and redacted summary of the last reply, if a server sent one.
fn server_reply(delivery: &RecipientDelivery) -> Option<String> {
    let code = delivery.smtp_code?;
    Some(match &delivery.smtp_reply_summary {
        Some(summary) => format!("{code} {}", ascii(summary)),
        None => code.to_string(),
    })
}

fn rfc822(timestamp: i64) -> String {
    mail_parser::DateTime::from_timestamp(timestamp).to_rfc822()
}

/// One line of readable text: control characters become spaces.
fn quoted(value: &str) -> String {
    value
        .chars()
        .take(QUOTED_LIMIT)
        .map(|character| {
            if character.is_control() {
                ' '
            } else {
                character
            }
        })
        .collect()
}

/// Printable ASCII for the structured part.
fn ascii(value: &str) -> String {
    quoted(value)
        .chars()
        .map(|character| if character.is_ascii() { character } else { '?' })
        .collect()
}

/// A value with no spaces or line breaks, for identifiers and codes.
fn token(value: &str) -> String {
    value
        .chars()
        .filter(char::is_ascii_graphic)
        .take(QUOTED_LIMIT)
        .collect()
}
