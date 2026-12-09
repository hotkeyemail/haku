//! Native outbound mail delivery.

use std::future::Future;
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
    /// The stream did not contain the declared number of bytes.
    #[error("prepared Message length does not match declaration")]
    LengthMismatch,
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
/// Returns an error on I/O failure, a missing final CRLF, or denied permission.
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
    let mut buffer = [0_u8; 8192];
    let mut line_start = true;
    let mut previous = [0_u8; 2];
    let mut count = 0_u64;
    loop {
        let n = reader.read(&mut buffer).await?;
        if n == 0 {
            break;
        }
        count = count.saturating_add(n as u64);
        if length.is_some_and(|expected| count > expected) {
            return Err(DataError::LengthMismatch);
        }
        let mut stuffed = Vec::with_capacity(n + 1);
        for &byte in &buffer[..n] {
            if line_start && byte == b'.' {
                stuffed.push(b'.');
            }
            stuffed.push(byte);
            line_start = byte == b'\n' && previous[1] == b'\r';
            previous = [previous[1], byte];
        }
        writer.write_all(&stuffed).await?;
    }
    if length.is_some_and(|expected| count != expected) {
        return Err(DataError::LengthMismatch);
    }
    if count < 2 || previous != *b"\r\n" {
        return Err(DataError::MissingFinalCrlf);
    }
    if !permission().await {
        return Err(DataError::PermissionDenied);
    }
    writer.write_all(b".\r\n").await?;
    writer.flush().await?;
    Ok(())
}
