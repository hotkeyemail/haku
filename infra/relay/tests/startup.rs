//! Check Relay startup through its executable.

use std::process::Command;

#[test]
fn rejects_an_invalid_dedicated_credential_without_printing_it() -> anyhow::Result<()> {
    let output = Command::new(env!("CARGO_BIN_EXE_haku-relay"))
        .env_clear()
        .env("HAKU_RELAY_HOSTNAME", "relay.example.test")
        .env("HAKU_RELAY_SECRET", "invalid-credential-sentinel")
        .output()?;
    assert!(!output.status.success());
    let stderr = String::from_utf8(output.stderr)?;
    assert!(stderr.contains("HAKU_RELAY_SECRET"));
    assert!(!stderr.contains("invalid-credential-sentinel"));
    Ok(())
}
