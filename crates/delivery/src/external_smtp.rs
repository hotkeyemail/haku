//! Authenticated delivery through a configured external SMTP provider.

use std::{fmt, future::Future, net::SocketAddr, pin::Pin, sync::Arc};

use haku_telemetry::redact::ReplyStage;
use mail_send::{Credentials, SmtpClient};
use rustls::{
    ClientConfig, RootCertStore,
    pki_types::{DnsName, ServerName},
};
use secrecy::{ExposeSecret, SecretString};
use smtp_proto::{AUTH_LOGIN, AUTH_PLAIN, EXT_START_TLS, EhloResponse};
use tokio::net::TcpStream;
use tokio_rustls::{TlsConnector, client::TlsStream};
use tokio_util::sync::CancellationToken;

use crate::{
    BatchOutcome, DeliveryAdapter, DeliveryBatch, DeliveryReason, RecipientOutcome,
    reply::Diagnostics,
    smtp::{self, COMMAND_TIMEOUT, close_after_rejection, greeting, pre_handoff, quit, temporary},
};

type TlsClient = SmtpClient<TlsStream<TcpStream>>;

/// A resolved SMTP endpoint with independent names for TLS and EHLO.
#[derive(Clone, Debug)]
pub struct SmtpEndpoint {
    /// The exact socket address to connect to.
    pub address: SocketAddr,
    /// The name or IP to verify against the peer certificate.
    pub tls_name: ServerName<'static>,
    /// The sending host name supplied with EHLO.
    pub ehlo_name: DnsName<'static>,
}

/// The required TLS mode for an external Sending Connection.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum ExternalTls {
    /// Establish TLS before receiving the SMTP greeting.
    Implicit,
    /// Require STARTTLS before AUTH or any envelope commands.
    StartTls,
}

/// External SMTP credentials with redacted debug output.
#[derive(Clone, Debug)]
pub struct SmtpCredentials {
    username: SecretString,
    password: SecretString,
}

impl SmtpCredentials {
    /// Stores the username and password used for SMTP AUTH.
    #[must_use]
    pub fn new(username: SecretString, password: SecretString) -> Self {
        Self { username, password }
    }
}

/// The platform certificate verifier could not be initialized.
#[derive(Debug, thiserror::Error)]
#[error("could not initialize the SMTP certificate verifier")]
pub struct TlsConfigurationError;

/// A certificate-verifying external SMTP delivery adapter.
pub struct ExternalSmtp {
    endpoint: SmtpEndpoint,
    mode: ExternalTls,
    credentials: SmtpCredentials,
    connector: TlsConnector,
}

impl fmt::Debug for ExternalSmtp {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter
            .debug_struct("ExternalSmtp")
            .field("endpoint", &self.endpoint)
            .field("mode", &self.mode)
            .finish_non_exhaustive()
    }
}

impl ExternalSmtp {
    /// Creates an adapter that verifies certificates using platform trust.
    ///
    /// # Errors
    ///
    /// Returns an error if the platform certificate verifier cannot be initialized.
    pub fn new(
        endpoint: SmtpEndpoint,
        mode: ExternalTls,
        credentials: SmtpCredentials,
    ) -> Result<Self, TlsConfigurationError> {
        let connector = mail_send::smtp::tls::build_tls_connector(false)
            .map_err(|_details| TlsConfigurationError)?;
        Ok(Self {
            endpoint,
            mode,
            credentials,
            connector,
        })
    }

    /// Creates an adapter that verifies certificates against explicit trust roots.
    #[must_use]
    pub fn with_roots(
        endpoint: SmtpEndpoint,
        mode: ExternalTls,
        credentials: SmtpCredentials,
        roots: RootCertStore,
    ) -> Self {
        let config = ClientConfig::builder()
            .with_root_certificates(roots)
            .with_no_client_auth();
        let connector = TlsConnector::from(Arc::new(config));
        Self {
            endpoint,
            mode,
            credentials,
            connector,
        }
    }

    async fn connect(
        &self,
        cancellation: &CancellationToken,
        diagnostics: &Diagnostics<'_>,
    ) -> Result<(TlsClient, EhloResponse<String>), RecipientOutcome> {
        let mut client = pre_handoff(
            cancellation,
            ReplyStage::Connect,
            diagnostics,
            SmtpClient::connect(self.endpoint.address, COMMAND_TIMEOUT),
        )
        .await?;

        if self.mode == ExternalTls::StartTls {
            greeting(&mut client, cancellation, diagnostics).await?;
            let cleartext = pre_handoff(
                cancellation,
                ReplyStage::Connect,
                diagnostics,
                client.ehlo(self.endpoint.ehlo_name.as_ref()),
            )
            .await?;
            if !cleartext.has_capability(EXT_START_TLS) {
                quit(&mut client).await;
                return Err(temporary(
                    ReplyStage::Tls,
                    DeliveryReason::StartTlsUnavailable,
                ));
            }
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
        }

        let mut client = pre_handoff(
            cancellation,
            ReplyStage::Tls,
            diagnostics,
            client.into_tls(&self.connector, &self.endpoint.tls_name.to_str()),
        )
        .await?;
        if self.mode == ExternalTls::Implicit {
            greeting(&mut client, cancellation, diagnostics).await?;
        }
        // RFC 3207 §4.2 discards all capabilities learned before the handshake.
        let mut capabilities = pre_handoff(
            cancellation,
            ReplyStage::Connect,
            diagnostics,
            client.ehlo(self.endpoint.ehlo_name.as_ref()),
        )
        .await?;
        // mail-send advertises support for MD5 mechanisms in its selection logic
        // even when their implementations are disabled at build time.
        capabilities.auth_mechanisms &= AUTH_PLAIN | AUTH_LOGIN;
        let auth = pre_handoff(cancellation, ReplyStage::Auth, diagnostics, async {
            let username = self.credentials.username.expose_secret();
            let password = self.credentials.password.expose_secret();
            client
                .authenticate(Credentials::new(username, password), &capabilities)
                .await?;
            Ok(())
        })
        .await;
        if let Err(outcome) = auth {
            close_after_rejection(&mut client, &outcome).await;
            return Err(outcome);
        }
        Ok((client, capabilities))
    }
}

impl DeliveryAdapter for ExternalSmtp {
    fn deliver<'a>(
        &'a self,
        batch: DeliveryBatch<'a>,
    ) -> Pin<Box<dyn Future<Output = BatchOutcome> + Send + 'a>> {
        Box::pin(async move {
            let secrets = [
                self.credentials.username.expose_secret(),
                self.credentials.password.expose_secret(),
            ];
            let diagnostics = Diagnostics::new(&secrets);
            let session = self.connect(batch.cancellation, &diagnostics);
            BatchOutcome::Recipients(smtp::deliver(batch, &diagnostics, session).await)
        })
    }
}
