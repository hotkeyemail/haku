//! Resolves and configures the shared external SMTP adapter for a loaded connection.

use std::time::Duration;

use haku_delivery::external_smtp::{ExternalSmtp, ExternalTls, SmtpCredentials, SmtpEndpoint};
use haku_telemetry::redact::ReplyStage;
use rustls::pki_types::{DnsName, ServerName};
use secrecy::SecretString;

use crate::config::{ConnectionSettings, SendingConnection, SmtpTls};

/// Bound a DNS lookup before starting the SMTP adapter.
const RESOLVE_TIMEOUT: Duration = Duration::from_secs(30);
/// Host name used in the SMTP greeting when the deployment has no Worker-specific host name.
const EHLO_NAME: &str = "worker.haku.invalid";

pub(crate) struct SmtpSetupError(pub(crate) ReplyStage, pub(crate) &'static str);

pub(crate) async fn connect(
    connection: &SendingConnection,
) -> Result<ExternalSmtp, SmtpSetupError> {
    let (
        ConnectionSettings::ExternalSmtp {
            host,
            port,
            tls,
            username,
        },
        Some(password),
    ) = (&connection.settings, &connection.password)
    else {
        return Err(SmtpSetupError(
            ReplyStage::Connect,
            "missing_smtp_configuration",
        ));
    };
    let credentials = SmtpCredentials::new(SecretString::from(username.clone()), password.clone());
    let host = host.strip_suffix('.').unwrap_or(host);
    let resolve =
        tokio::time::timeout(RESOLVE_TIMEOUT, tokio::net::lookup_host((host, *port))).await;
    let address = match resolve {
        Ok(Ok(mut addresses)) => addresses.next(),
        Ok(Err(_)) => None,
        Err(_) => return Err(SmtpSetupError(ReplyStage::Connect, "timeout")),
    }
    .ok_or(SmtpSetupError(
        ReplyStage::Connect,
        "host_resolution_failed",
    ))?;
    let endpoint = SmtpEndpoint {
        address,
        tls_name: ServerName::try_from(host.to_owned())
            .map_err(|_error| SmtpSetupError(ReplyStage::Tls, "invalid_tls_name"))?,
        ehlo_name: DnsName::try_from(EHLO_NAME).expect("Worker EHLO name is a DNS name"),
    };
    let mode = match tls {
        SmtpTls::ImplicitTls => ExternalTls::Implicit,
        SmtpTls::Starttls => ExternalTls::StartTls,
    };
    ExternalSmtp::new(endpoint, mode, credentials)
        .map_err(|_error| SmtpSetupError(ReplyStage::Tls, "tls_configuration_failed"))
}
