//! SMTP DATA framing preserves prepared message bytes.

use haku_delivery::write_data;
use tokio::io::AsyncReadExt;

#[tokio::test]
async fn dot_lines_are_stuffed_without_changing_prepared_bytes() {
    let (mut receiver, mut sender) = tokio::io::duplex(1024);
    let message = b".first\r\n..second\r\nlast\r\n";
    write_data(&mut &message[..], &mut sender, || async { true })
        .await
        .expect("valid DATA is written");
    drop(sender);
    let mut wire = Vec::new();
    receiver
        .read_to_end(&mut wire)
        .await
        .expect("receiver reads DATA");
    assert_eq!(wire, b"..first\r\n...second\r\nlast\r\n.\r\n");
}

#[tokio::test]
async fn crlf_split_across_reads_still_stuffs_the_next_line() {
    let (mut receiver, mut sender) = tokio::io::duplex(1024);
    let mut message = b"a\r".as_slice().chain(b"\n.b\r\n".as_slice());
    write_data(&mut message, &mut sender, || async { true })
        .await
        .expect("valid DATA is written");
    drop(sender);
    let mut wire = Vec::new();
    receiver
        .read_to_end(&mut wire)
        .await
        .expect("receiver reads DATA");
    assert_eq!(wire, b"a\r\n..b\r\n.\r\n");
}

#[tokio::test]
async fn missing_final_crlf_never_releases_the_terminator() {
    let (mut receiver, mut sender) = tokio::io::duplex(1024);
    let result = write_data(&mut &b"body"[..], &mut sender, || async { true }).await;
    assert!(matches!(
        result,
        Err(haku_delivery::DataError::MissingFinalCrlf)
    ));
    drop(sender);
    let mut wire = Vec::new();
    receiver
        .read_to_end(&mut wire)
        .await
        .expect("receiver reads DATA");
    assert_eq!(wire, b"body");
}

#[tokio::test]
async fn denied_handoff_never_releases_the_terminator() {
    let (mut receiver, mut sender) = tokio::io::duplex(1024);
    let result = write_data(&mut &b"body\r\n"[..], &mut sender, || async { false }).await;
    assert!(matches!(
        result,
        Err(haku_delivery::DataError::PermissionDenied)
    ));
    drop(sender);
    let mut wire = Vec::new();
    receiver
        .read_to_end(&mut wire)
        .await
        .expect("receiver reads DATA");
    assert_eq!(wire, b"body\r\n");
}

#[tokio::test]
async fn incorrect_message_length_never_releases_the_terminator() {
    let (mut receiver, mut sender) = tokio::io::duplex(1024);
    let result =
        haku_delivery::write_data_exact(&mut &b"body\r\n"[..], &mut sender, 7, || async { true })
            .await;
    assert!(matches!(
        result,
        Err(haku_delivery::DataError::LengthMismatch)
    ));
    drop(sender);
    let mut wire = Vec::new();
    receiver
        .read_to_end(&mut wire)
        .await
        .expect("receiver reads DATA");
    assert_eq!(wire, b"body\r\n");
}

async fn wire_after_refusal(chunks: &[&[u8]]) -> Vec<u8> {
    let (mut receiver, mut sender) = tokio::io::duplex(1024);
    let mut message: Box<dyn tokio::io::AsyncRead + Unpin> = Box::new(&b""[..]);
    for chunk in chunks {
        message = Box::new(message.chain(*chunk));
    }
    let result = write_data(&mut message, &mut sender, || async { true }).await;
    assert!(
        matches!(result, Err(haku_delivery::DataError::BareLineEnding)),
        "{result:?}"
    );
    drop(sender);
    let mut wire = Vec::new();
    receiver
        .read_to_end(&mut wire)
        .await
        .expect("receiver reads DATA");
    wire
}

#[tokio::test]
async fn a_bare_lf_or_cr_is_refused_without_a_terminator_or_the_offending_bytes() {
    for message in [
        &b"a\n.\r\nMAIL FROM:<x@y.test>\r\n"[..],
        &b"a\r.\r\nb\r\n"[..],
        &b"a\nb\r\n"[..],
        &b"a\rb\r\n"[..],
        &b"a\r\r\n"[..],
        &b"a\r\n\nb\r\n"[..],
    ] {
        let wire = wire_after_refusal(&[message]).await;
        // The block containing the bare byte never reaches the wire.
        assert_eq!(
            wire,
            b"",
            "{}",
            String::from_utf8_lossy(message).escape_debug()
        );
    }
}

#[tokio::test]
async fn a_cr_that_ends_the_stream_never_reaches_the_wire() {
    assert_eq!(wire_after_refusal(&[b"a\r\nb\r"]).await, b"a\r\nb");
}

#[tokio::test]
async fn a_bare_cr_split_across_reads_is_refused_and_a_split_crlf_is_not() {
    // The CR ends one read, the next read starts with something other than LF. The CR is
    // held back, so only the bytes before it were written.
    assert_eq!(wire_after_refusal(&[b"a\r", b"b\r\n"]).await, b"a");
    // The LF starts a read after a read that did not end in CR.
    assert_eq!(wire_after_refusal(&[b"a", b"\nb\r\n"]).await, b"a");
    // A CRLF split across reads is valid and still stuffs the next line.
    let (mut receiver, mut sender) = tokio::io::duplex(1024);
    let mut message = b"a\r".as_slice().chain(b"\n.b\r\n".as_slice());
    write_data(&mut message, &mut sender, || async { true })
        .await
        .expect("a split CRLF is valid");
    drop(sender);
    let mut wire = Vec::new();
    receiver.read_to_end(&mut wire).await.expect("read");
    assert_eq!(wire, b"a\r\n..b\r\n.\r\n");
}
