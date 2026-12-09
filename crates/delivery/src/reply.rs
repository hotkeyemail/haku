//! SMTP reply validation and redaction at the adapter boundary.

use haku_telemetry::redact::{ReplyStage, reply_summary};
use mail_send::Error;
use rustls::CertificateError;
use smtp_proto::{
    Response,
    response::parser::{MAX_RESPONSE_LENGTH, ResponseReceiver},
};
use tokio::io::{AsyncBufReadExt, AsyncRead, AsyncReadExt, BufReader};

use crate::{DeliveryFailure, DeliveryReason, RecipientOutcome};

pub(super) struct Diagnostics<'a> {
    password: Option<&'a str>,
}

impl<'a> Diagnostics<'a> {
    pub(super) fn new(password: Option<&'a str>) -> Self {
        Self {
            password: password.filter(|password| !password.is_empty()),
        }
    }

    pub(super) fn rejection(
        &self,
        stage: ReplyStage,
        reply: &Response<String>,
    ) -> RecipientOutcome {
        let failure = self.reply_failure(stage, reply);
        // RFC 5321 §4.5.3.1.10: a legacy 552 at RCPT may mean too many
        // recipients. Prefer an explicit enhanced status when it is present.
        let recipient_limit = stage == ReplyStage::Rcpt
            && reply.code() == 552
            && matches!(failure.enhanced_status, None | Some([5, 5, 3]));
        if (500..600).contains(&reply.code())
            && !matches!(stage, ReplyStage::Tls | ReplyStage::Auth)
            && !recipient_limit
        {
            RecipientOutcome::Permanent(failure)
        } else {
            RecipientOutcome::Temporary(failure)
        }
    }

    pub(super) fn reply_failure(
        &self,
        stage: ReplyStage,
        reply: &Response<String>,
    ) -> DeliveryFailure {
        let reason = match (stage, reply.code()) {
            (ReplyStage::Auth, _) => DeliveryReason::AuthenticationFailed,
            (_, 400..=599) => DeliveryReason::Rejected,
            _ => DeliveryReason::InvalidReply,
        };
        let enhanced_status = (matches!(reply.esc[0], 2 | 4 | 5)
            && u16::from(reply.esc[0]) == reply.code() / 100)
            .then_some(reply.esc);
        DeliveryFailure {
            stage,
            reason,
            smtp_code: Some(reply.code()),
            enhanced_status,
            smtp_reply_summary: self.summary(stage, reply.message()),
        }
    }

    pub(super) fn outcome(&self, stage: ReplyStage, error: &Error) -> RecipientOutcome {
        if let Error::UnexpectedReply(reply) | Error::AuthenticationFailed(reply) = error {
            self.rejection(stage, reply)
        } else {
            RecipientOutcome::Temporary(self.failure(stage, error))
        }
    }

    pub(super) fn failure(&self, stage: ReplyStage, error: &Error) -> DeliveryFailure {
        let reason = match error {
            Error::UnexpectedReply(reply) | Error::AuthenticationFailed(reply) => {
                return self.reply_failure(stage, reply);
            }
            Error::Io(_) => DeliveryReason::Io,
            Error::Timeout => DeliveryReason::Timeout,
            Error::Tls(error) => tls_reason(error),
            Error::InvalidTLSName => DeliveryReason::TlsFailed,
            Error::MissingStartTls => DeliveryReason::StartTlsUnavailable,
            Error::UnsupportedAuthMechanism | Error::MissingCredentials => {
                DeliveryReason::AuthenticationUnavailable
            }
            Error::Auth(_) | Error::Base64(_) => DeliveryReason::AuthenticationFailed,
            Error::UnparseableReply | Error::MissingMailFrom | Error::MissingRcptTo => {
                DeliveryReason::InvalidReply
            }
        };
        DeliveryFailure::new(stage, reason)
    }

    fn summary(&self, stage: ReplyStage, reply: &str) -> Option<String> {
        let redacted = self
            .password
            .filter(|password| reply.contains(*password))
            .map(|password| reply.replace(password, "[redacted]"));
        reply_summary(stage, redacted.as_deref().unwrap_or(reply))
            .filter(|summary| !summary.is_empty())
    }
}

fn tls_reason(error: &rustls::Error) -> DeliveryReason {
    if let rustls::Error::InvalidCertificate(certificate) = error {
        if matches!(
            certificate,
            CertificateError::NotValidForName | CertificateError::NotValidForNameContext { .. }
        ) {
            DeliveryReason::CertificateNameMismatch
        } else {
            DeliveryReason::CertificateInvalid
        }
    } else {
        DeliveryReason::TlsFailed
    }
}

/// A final reply needs strict framing because it can confirm an otherwise
/// uncertain handoff. The general SMTP parser accepts LF-only lines.
pub(super) async fn read_final_reply(
    stream: &mut (impl AsyncRead + Unpin),
) -> mail_send::Result<Response<String>> {
    let mut reader = BufReader::new(stream.take(MAX_RESPONSE_LENGTH as u64));
    let mut wire = Vec::new();
    let mut expected = None;
    loop {
        let start = wire.len();
        reader.read_until(b'\n', &mut wire).await?;
        let line = wire[start..]
            .strip_suffix(b"\r\n")
            .ok_or(Error::UnparseableReply)?;
        let (code, tail) = line.split_at_checked(3).ok_or(Error::UnparseableReply)?;
        if !code.iter().all(u8::is_ascii_digit)
            || expected.is_some_and(|first| code != first)
            || tail.contains(&b'\r')
        {
            return Err(Error::UnparseableReply);
        }
        match tail {
            [b'-', ..] => expected = Some([code[0], code[1], code[2]]),
            [] | [b' ', ..] => break,
            _ => return Err(Error::UnparseableReply),
        }
    }
    ResponseReceiver::default()
        .parse(&mut wire.iter())
        .map_err(|_error| Error::UnparseableReply)
}
