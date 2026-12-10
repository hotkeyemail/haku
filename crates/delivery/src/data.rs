//! SMTP DATA framing for an immutable prepared Message.

use std::{future::Future, time::Duration};
use tokio::io::{AsyncRead, AsyncReadExt, AsyncWrite, AsyncWriteExt};

/// Errors while streaming a prepared Message into SMTP DATA.
#[derive(Debug, thiserror::Error)]
pub enum DataError {
    /// Reading the Message or writing to the SMTP connection failed.
    #[error("DATA stream failed")]
    Io(#[from] std::io::Error),
    /// A prepared Message must end in CRLF before it is handed off.
    #[error("prepared Message does not end in CRLF")]
    MissingFinalCrlf,
    /// The Message holds a CR not followed by LF or an LF not preceded by CR.
    ///
    /// A receiver that accepts bare line endings could end DATA early (SMTP smuggling).
    #[error("prepared Message contains a bare CR or LF")]
    BareLineEnding,
    /// The stream did not contain the declared number of bytes.
    #[error("prepared Message length does not match declaration")]
    LengthMismatch,
    /// Reading or writing a block exceeded its deadline.
    #[error("DATA block timed out")]
    Timeout,
    /// The caller did not grant permission to hand off the Message.
    #[error("handoff permission denied")]
    PermissionDenied,
}

/// Streams a prepared Message, then writes the SMTP terminator if permitted.
///
/// The caller must drop the connection on any error. The terminator may have
/// partially reached the receiver when a write fails after permission.
///
/// # Errors
///
/// Returns an error on I/O failure, a block timeout, a bare CR or LF, a missing final CRLF, or
/// denied permission.
pub async fn write_data<R, W, F, P>(
    reader: &mut R,
    writer: &mut W,
    permission: F,
) -> Result<(), DataError>
where
    R: AsyncRead + Unpin,
    W: AsyncWrite + Unpin,
    F: FnOnce() -> P,
    P: Future<Output = bool>,
{
    write_data_inner(reader, writer, None, permission).await
}

/// Writes DATA only if the stream matches its declared length.
///
/// # Errors
///
/// Returns an error if the stream length is incorrect or writing DATA fails.
pub async fn write_data_exact<R, W, F, P>(
    reader: &mut R,
    writer: &mut W,
    length: u64,
    permission: F,
) -> Result<(), DataError>
where
    R: AsyncRead + Unpin,
    W: AsyncWrite + Unpin,
    F: FnOnce() -> P,
    P: Future<Output = bool>,
{
    write_data_inner(reader, writer, Some(length), permission).await
}

async fn write_data_inner<R, W, F, P>(
    reader: &mut R,
    writer: &mut W,
    length: Option<u64>,
    permission: F,
) -> Result<(), DataError>
where
    R: AsyncRead + Unpin,
    W: AsyncWrite + Unpin,
    F: FnOnce() -> P,
    P: Future<Output = bool>,
{
    write_payload(reader, writer, length).await?;
    if !permission().await {
        return Err(DataError::PermissionDenied);
    }
    write_terminator(writer).await
}

/// RFC 5321 §4.5.3.2.5 gives each DATA block at least three minutes.
const DATA_BLOCK_TIMEOUT: Duration = Duration::from_mins(3);
/// Bytes of the prepared Message processed per streaming block.
const DATA_BLOCK_BYTES: usize = 8 * 1024;

pub(crate) async fn write_payload<R, W>(
    reader: &mut R,
    writer: &mut W,
    length: Option<u64>,
) -> Result<(), DataError>
where
    R: AsyncRead + Unpin + ?Sized,
    W: AsyncWrite + Unpin,
{
    let mut buffer = vec![0_u8; DATA_BLOCK_BYTES];
    let mut stuffed = Vec::with_capacity(buffer.len() * 2);
    let mut line_start = true;
    let mut previous = [0_u8; 2];
    let mut count = 0_u64;
    loop {
        let n = block_timeout(reader.read(&mut buffer)).await?;
        if n == 0 {
            break;
        }
        count = count.saturating_add(n as u64);
        if length.is_some_and(|expected| count > expected) {
            return Err(DataError::LengthMismatch);
        }
        // Refuse before writing any of this block, so the bare byte never reaches the wire.
        let mut cr = previous[1] == b'\r';
        for &byte in &buffer[..n] {
            if cr != (byte == b'\n') {
                return Err(DataError::BareLineEnding);
            }
            cr = byte == b'\r';
        }
        // A CR that ended the last block is written only now that its LF has arrived.
        stuffed.clear();
        if previous[1] == b'\r' {
            stuffed.push(b'\r');
        }
        for &byte in &buffer[..n] {
            if line_start && byte == b'.' {
                stuffed.push(b'.');
            }
            stuffed.push(byte);
            line_start = byte == b'\n' && previous[1] == b'\r';
            previous = [previous[1], byte];
        }
        if previous[1] == b'\r' {
            stuffed.pop();
        }
        block_timeout(writer.write_all(&stuffed)).await?;
    }
    if length.is_some_and(|expected| count != expected) {
        return Err(DataError::LengthMismatch);
    }
    if previous[1] == b'\r' {
        return Err(DataError::BareLineEnding);
    }
    if count < 2 || previous != *b"\r\n" {
        return Err(DataError::MissingFinalCrlf);
    }
    // A buffered TLS write must reach the socket before permission is requested.
    block_timeout(writer.flush()).await
}

pub(crate) async fn write_terminator(
    writer: &mut (impl AsyncWrite + Unpin),
) -> Result<(), DataError> {
    block_timeout(async {
        writer.write_all(b".\r\n").await?;
        writer.flush().await?;
        Ok(())
    })
    .await
}

async fn block_timeout<T>(
    operation: impl Future<Output = std::io::Result<T>>,
) -> Result<T, DataError> {
    Ok(tokio::time::timeout(DATA_BLOCK_TIMEOUT, operation)
        .await
        .map_err(|_elapsed| DataError::Timeout)??)
}
