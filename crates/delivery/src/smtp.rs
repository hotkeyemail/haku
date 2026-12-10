//! Command-by-command SMTP exchange, shared by native delivery callers.

use std::{fmt::Write as _, future::Future, time::Duration};

use haku_core::email_address::EmailAddress;
use haku_telemetry::redact::ReplyStage;
use mail_send::{Error, SmtpClient};
use smtp_proto::{EXT_8BIT_MIME, EXT_SIZE, EhloResponse};
use tokio::{
    io::{AsyncBufReadExt, AsyncRead, AsyncWrite, BufReader},
    net::TcpStream,
    time::timeout,
};
use tokio_rustls::{TlsConnector, client::TlsStream};
use tokio_util::sync::CancellationToken;

use crate::{
    DeliveryBatch, DeliveryFailure, DeliveryReason, RecipientOutcome,
    data::{DataError, write_payload, write_terminator},
    reply::{Diagnostics, read_final_reply},
};

/// RFC 5321 §4.5.3.2 gives the greeting, MAIL and each RCPT five minutes.
pub(super) const COMMAND_TIMEOUT: Duration = Duration::from_mins(5);
/// RFC 5321 §4.5.3.2.4 gives the reply to DATA two minutes.
const DATA_INITIATION_TIMEOUT: Duration = Duration::from_mins(2);
/// RFC 5321 §4.5.3.2.6 gives the reply to the terminator ten minutes.
const FINAL_REPLY_TIMEOUT: Duration = Duration::from_mins(10);
/// Bounds connection cleanup after the outcome is already known.
const QUIT_TIMEOUT: Duration = Duration::from_secs(2);

pub(super) async fn deliver<S: AsyncRead + AsyncWrite + Unpin>(
    batch: DeliveryBatch<'_>,
    diagnostics: &Diagnostics<'_>,
    session: impl Future<Output = Result<(SmtpClient<S>, EhloResponse<String>), RecipientOutcome>>,
) -> Vec<RecipientOutcome> {
    let mut recipients = vec![None; batch.recipients.len()];
    if recipients.is_empty() {
        return Vec::new();
    }

    let result = match session.await {
        Ok((mut client, capabilities)) => {
            transact(
                &mut client,
                &capabilities,
                batch,
                diagnostics,
                &mut recipients,
            )
            .await
        }
        Err(outcome) => Err(outcome),
    };
    let completion = match result {
        Ok(()) => RecipientOutcome::Accepted,
        Err(outcome) => outcome,
    };
    recipients
        .into_iter()
        .map(|recipient| recipient.unwrap_or_else(|| completion.clone()))
        .collect()
}

pub(super) async fn greeting<S: AsyncRead + AsyncWrite + Unpin>(
    client: &mut SmtpClient<S>,
    cancellation: &CancellationToken,
    diagnostics: &Diagnostics<'_>,
) -> Result<(), RecipientOutcome> {
    let response = pre_handoff(
        cancellation,
        ReplyStage::Connect,
        diagnostics,
        deadline(COMMAND_TIMEOUT, client.read()),
    )
    .await?;
    if response.code() == 220 {
        Ok(())
    } else {
        Err(diagnostics.rejection(ReplyStage::Connect, &response))
    }
}

pub(super) async fn ehlo<S: AsyncRead + AsyncWrite + Unpin>(
    client: &mut SmtpClient<S>,
    name: &str,
    cancellation: &CancellationToken,
    diagnostics: &Diagnostics<'_>,
) -> Result<EhloResponse<String>, RecipientOutcome> {
    pre_handoff(
        cancellation,
        ReplyStage::Connect,
        diagnostics,
        client.ehlo(name),
    )
    .await
}

pub(super) async fn start_tls(
    mut client: SmtpClient<TcpStream>,
    connector: &TlsConnector,
    server_name: &str,
    cancellation: &CancellationToken,
    diagnostics: &Diagnostics<'_>,
) -> Result<SmtpClient<TlsStream<TcpStream>>, RecipientOutcome> {
    let response = pre_handoff(
        cancellation,
        ReplyStage::Tls,
        diagnostics,
        client.cmd(b"STARTTLS\r\n"),
    )
    .await?;
    if response.code() != 220 {
        let outcome = diagnostics.rejection(ReplyStage::Tls, &response);
        close_after_rejection(&mut client, &outcome).await;
        return Err(outcome);
    }
    pre_handoff(
        cancellation,
        ReplyStage::Tls,
        diagnostics,
        client.into_tls(connector, server_name),
    )
    .await
}

async fn transact<S: AsyncRead + AsyncWrite + Unpin>(
    client: &mut SmtpClient<S>,
    capabilities: &EhloResponse<String>,
    batch: DeliveryBatch<'_>,
    diagnostics: &Diagnostics<'_>,
    recipients: &mut [Option<RecipientOutcome>],
) -> Result<(), RecipientOutcome> {
    let command = match mail_command(capabilities, &batch) {
        Ok(command) => command,
        Err(outcome) => {
            quit(client).await;
            return Err(outcome);
        }
    };
    let response = pre_handoff(
        batch.cancellation,
        ReplyStage::Mail,
        diagnostics,
        client.cmd(command),
    )
    .await?;
    if response.code() != 250 {
        let outcome = diagnostics.rejection(ReplyStage::Mail, &response);
        close_after_rejection(client, &outcome).await;
        return Err(outcome);
    }

    let accepted = send_recipients(
        client,
        batch.recipients,
        batch.cancellation,
        diagnostics,
        recipients,
    )
    .await?;
    if accepted.is_empty() {
        quit(client).await;
        return Ok(());
    }

    client.timeout = DATA_INITIATION_TIMEOUT;
    let response = pre_handoff(
        batch.cancellation,
        ReplyStage::Data,
        diagnostics,
        client.cmd(b"DATA\r\n"),
    )
    .await?;
    if response.code() != 354 {
        let outcome = diagnostics.rejection(ReplyStage::Data, &response);
        close_after_rejection(client, &outcome).await;
        return Err(outcome);
    }

    send_payload(client, batch, accepted, diagnostics).await?;
    finish(client, diagnostics).await
}

fn mail_command(
    capabilities: &EhloResponse<String>,
    batch: &DeliveryBatch<'_>,
) -> Result<String, RecipientOutcome> {
    capability_check(capabilities, batch).map_err(RecipientOutcome::Permanent)?;
    let mut command = format!(
        "MAIL FROM:<{}>",
        batch.envelope_sender.map_or("", EmailAddress::as_str)
    );
    if capabilities.has_capability(EXT_SIZE) {
        write!(&mut command, " SIZE={}", batch.message_length).expect("formatting into String");
    }
    if batch.has_8bit_body {
        command.push_str(" BODY=8BITMIME");
    }
    command.push_str("\r\n");
    Ok(command)
}

pub(super) fn capability_check(
    capabilities: &EhloResponse<String>,
    batch: &DeliveryBatch<'_>,
) -> Result<(), DeliveryFailure> {
    let size = capabilities.size as u64;
    // RFC 1870 §3 reserves zero to mean no fixed maximum.
    if capabilities.has_capability(EXT_SIZE) && size != 0 && batch.message_length > size {
        return Err(DeliveryFailure::new(
            ReplyStage::Mail,
            DeliveryReason::SizeLimit(size),
        ));
    }
    if batch.has_8bit_body && !capabilities.has_capability(EXT_8BIT_MIME) {
        return Err(DeliveryFailure::new(
            ReplyStage::Mail,
            DeliveryReason::EightBitMimeUnavailable,
        ));
    }
    Ok(())
}

async fn send_recipients<S: AsyncRead + AsyncWrite + Unpin>(
    client: &mut SmtpClient<S>,
    recipients: &[EmailAddress],
    cancellation: &CancellationToken,
    diagnostics: &Diagnostics<'_>,
    outcomes: &mut [Option<RecipientOutcome>],
) -> Result<Vec<usize>, RecipientOutcome> {
    let mut accepted = Vec::new();
    for (index, (recipient, outcome)) in recipients.iter().zip(outcomes).enumerate() {
        let command = format!("RCPT TO:<{recipient}>\r\n");
        let response = pre_handoff(
            cancellation,
            ReplyStage::Rcpt,
            diagnostics,
            client.cmd(command),
        )
        .await?;
        match response.code() {
            250 | 251 => accepted.push(index),
            // 421 closes the channel, so later RCPT commands cannot be sent.
            421 => return Err(diagnostics.rejection(ReplyStage::Rcpt, &response)),
            400..=599 => *outcome = Some(diagnostics.rejection(ReplyStage::Rcpt, &response)),
            _ => return Err(diagnostics.rejection(ReplyStage::Rcpt, &response)),
        }
    }
    Ok(accepted)
}

async fn send_payload<S: AsyncRead + AsyncWrite + Unpin>(
    client: &mut SmtpClient<S>,
    batch: DeliveryBatch<'_>,
    accepted: Vec<usize>,
    diagnostics: &Diagnostics<'_>,
) -> Result<(), RecipientOutcome> {
    let stage = ReplyStage::Data;
    tokio::select! {
        biased;
        () = batch.cancellation.cancelled() => return Err(temporary(stage, DeliveryReason::Cancelled)),
        result = write_payload(batch.message, &mut client.stream, Some(batch.message_length)) => {
            result.map_err(|error| match error {
                // The Message itself is unfit for SMTP, so a retry would fail the same way.
                DataError::BareLineEnding => RecipientOutcome::Permanent(DeliveryFailure::new(
                    stage,
                    data_reason(&error),
                )),
                DataError::Io(_)
                | DataError::MissingFinalCrlf
                | DataError::LengthMismatch
                | DataError::Timeout
                | DataError::PermissionDenied => temporary(stage, data_reason(&error)),
            })?;
        }
    }

    // Let the first reply bytes win the race. Racing the entire reply read
    // could discard a fragment and release the terminator mid-reply.
    let mut reply_client = SmtpClient {
        stream: BufReader::new(&mut client.stream),
        timeout: COMMAND_TIMEOUT,
    };
    tokio::select! {
        biased;
        () = batch.cancellation.cancelled() => Err(temporary(stage, DeliveryReason::Cancelled)),
        available = reply_client.stream.fill_buf() => {
            available.map_err(|error| diagnostics.outcome(stage, &Error::Io(error)))?;
            let response = pre_handoff(
                batch.cancellation,
                stage,
                diagnostics,
                deadline(COMMAND_TIMEOUT, reply_client.read()),
            )
            .await?;
            Err(diagnostics.rejection(stage, &response))
        }
        allowed = timeout(COMMAND_TIMEOUT, async { (batch.handoff_permission)(accepted).await }) => match allowed {
            Ok(false) => Err(temporary(stage, DeliveryReason::HandoffDenied)),
            Err(_elapsed) => Err(temporary(stage, DeliveryReason::Timeout)),
            Ok(true) if batch.cancellation.is_cancelled() => Err(temporary(stage, DeliveryReason::Cancelled)),
            Ok(true) => Ok(()),
        },
    }
}

async fn finish<S: AsyncRead + AsyncWrite + Unpin>(
    client: &mut SmtpClient<S>,
    diagnostics: &Diagnostics<'_>,
) -> Result<(), RecipientOutcome> {
    let stage = ReplyStage::FinalReply;
    write_terminator(&mut client.stream)
        .await
        .map_err(|error| {
            RecipientOutcome::Unconfirmed(DeliveryFailure::new(stage, data_reason(&error)))
        })?;
    // The terminator might be on the wire. Collect a bounded reply even if the
    // caller loses its claim so it can still checkpoint under the same generation.
    let reply = deadline(FINAL_REPLY_TIMEOUT, read_final_reply(&mut client.stream))
        .await
        .map_err(|error| RecipientOutcome::Unconfirmed(diagnostics.failure(stage, &error)))?;
    match reply.code() {
        250 => {
            quit(client).await;
            Ok(())
        }
        400..=599 => {
            let outcome = diagnostics.rejection(stage, &reply);
            close_after_rejection(client, &outcome).await;
            Err(outcome)
        }
        _ => Err(RecipientOutcome::Unconfirmed(
            diagnostics.reply_failure(stage, &reply),
        )),
    }
}

pub(super) async fn close_after_rejection<S: AsyncRead + AsyncWrite + Unpin>(
    client: &mut SmtpClient<S>,
    outcome: &RecipientOutcome,
) {
    if let RecipientOutcome::Temporary(failure) | RecipientOutcome::Permanent(failure) = outcome
        && failure
            .smtp_code
            .is_some_and(|code| code != 421 && (400..=599).contains(&code))
    {
        quit(client).await;
    }
}

pub(super) async fn quit<S: AsyncRead + AsyncWrite + Unpin>(client: &mut SmtpClient<S>) {
    client.timeout = QUIT_TIMEOUT;
    let closing = client.cmd(b"QUIT\r\n").await;
    if !matches!(closing, Ok(reply) if reply.code() == 221) {
        tracing::debug!(
            event = "smtp.quit_failed",
            "SMTP QUIT failed after the attempt result was known"
        );
    }
}

async fn deadline<T>(
    duration: Duration,
    operation: impl Future<Output = mail_send::Result<T>>,
) -> mail_send::Result<T> {
    timeout(duration, operation)
        .await
        .map_err(|_elapsed| Error::Timeout)?
}

pub(super) async fn pre_handoff<T>(
    cancellation: &CancellationToken,
    stage: ReplyStage,
    diagnostics: &Diagnostics<'_>,
    operation: impl Future<Output = mail_send::Result<T>>,
) -> Result<T, RecipientOutcome> {
    tokio::select! {
        biased;
        () = cancellation.cancelled() => Err(temporary(stage, DeliveryReason::Cancelled)),
        result = operation => result.map_err(|error| diagnostics.outcome(stage, &error)),
    }
}

pub(super) fn temporary(stage: ReplyStage, reason: DeliveryReason) -> RecipientOutcome {
    RecipientOutcome::Temporary(DeliveryFailure::new(stage, reason))
}

fn data_reason(error: &DataError) -> DeliveryReason {
    match error {
        DataError::Io(_) => DeliveryReason::Io,
        DataError::MissingFinalCrlf => DeliveryReason::MessageMissingFinalCrlf,
        DataError::BareLineEnding => DeliveryReason::MessageBareLineEnding,
        DataError::LengthMismatch => DeliveryReason::MessageLengthMismatch,
        DataError::Timeout => DeliveryReason::Timeout,
        DataError::PermissionDenied => DeliveryReason::HandoffDenied,
    }
}
