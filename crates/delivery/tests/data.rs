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
