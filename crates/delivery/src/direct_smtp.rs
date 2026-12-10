//! Native SMTP on an already resolved direct-to-MX destination.

use std::{fmt, future::ready, net::SocketAddr, time::Duration};

use haku_telemetry::redact::ReplyStage;
use mail_send::SmtpClient;
use rustls::pki_types::DnsName;
use smtp_proto::{EXT_START_TLS, EhloResponse};
use tokio::{
    io::{AsyncRead, AsyncWrite},
    net::TcpStream,
};
use tokio_rustls::{TlsConnector, client::TlsStream};
use tokio_util::sync::CancellationToken;

use crate::{
    DeliveryBatch, DeliveryFailure, RecipientOutcome,
    reply::Diagnostics,
    smtp::{self, COMMAND_TIMEOUT, greeting, pre_handoff, quit},
};

/// Bound each TCP dial independently of the RFC 5321 greeting deadline.
const CONNECT_TIMEOUT: Duration = Duration::from_secs(30);

/// An invalid direct-to-MX SMTP client configuration.
#[derive(Debug, thiserror::Error)]
pub enum ConfigurationError {
    /// The name for EHLO is not a DNS host name.
    #[error("invalid SMTP EHLO host name")]
    EhloName,
    /// The SMTP TLS client could not be initialized.
    #[error("could not initialize the opportunistic SMTP TLS client")]
    Tls,
}

/// What happened while trying one checked destination address.
#[derive(Debug)]
pub enum CandidateOutcome {
    /// Greeting, EHLO, TCP or TLS failed before the SMTP envelope was sent.
    Unavailable(RecipientOutcome),
    /// The server cannot accept the prepared Message size or body encoding.
    Incompatible(DeliveryFailure),
    /// The SMTP exchange ran, with one result per recipient in request order.
    Recipients(Vec<RecipientOutcome>),
}

/// Direct SMTP with opportunistic, non-verifying STARTTLS and no authentication.
pub struct DirectSmtp {
    ehlo_name: DnsName<'static>,
    connector: TlsConnector,
}

impl fmt::Debug for DirectSmtp {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter.debug_struct("DirectSmtp").finish_non_exhaustive()
    }
}

impl DirectSmtp {
    /// Configures the local host name to present in EHLO.
    ///
    /// # Errors
    ///
    /// Returns an error if the host name is invalid or TLS setup fails.
    pub fn new(ehlo_name: String) -> Result<Self, ConfigurationError> {
        Ok(Self {
            ehlo_name: DnsName::try_from(ehlo_name)
                .map_err(|_details| ConfigurationError::EhloName)?,
            connector: mail_send::smtp::tls::build_tls_connector(true)
                .map_err(|_details| ConfigurationError::Tls)?,
        })
    }

    /// Tries one checked socket address. The name is only used for TLS server name indication.
    pub async fn deliver(
        &self,
        address: SocketAddr,
        server_name: &str,
        batch: DeliveryBatch<'_>,
    ) -> CandidateOutcome {
        let diagnostics = Diagnostics::new(None);
        let cancellation = batch.cancellation;
        let (client, capabilities) = match self.connect(cancellation, &diagnostics, address).await {
            Ok(session) => session,
            Err(outcome) => return CandidateOutcome::Unavailable(outcome),
        };
        if !capabilities.has_capability(EXT_START_TLS) {
            return transact(client, capabilities, batch, &diagnostics).await;
        }
        match self
            .start_tls(client, server_name, cancellation, &diagnostics)
            .await
        {
            Ok((client, capabilities)) => transact(client, capabilities, batch, &diagnostics).await,
            Err(outcome) => CandidateOutcome::Unavailable(outcome),
        }
    }

    async fn connect(
        &self,
        cancellation: &CancellationToken,
        diagnostics: &Diagnostics<'_>,
        address: SocketAddr,
    ) -> Result<(SmtpClient<TcpStream>, EhloResponse<String>), RecipientOutcome> {
        let mut client = pre_handoff(
            cancellation,
            ReplyStage::Connect,
            diagnostics,
            SmtpClient::connect(address, CONNECT_TIMEOUT),
        )
        .await?;
        client.timeout = COMMAND_TIMEOUT;
        greeting(&mut client, cancellation, diagnostics).await?;
        let capabilities = smtp::ehlo(
            &mut client,
            self.ehlo_name.as_ref(),
            cancellation,
            diagnostics,
        )
        .await?;
        Ok((client, capabilities))
    }

    async fn start_tls(
        &self,
        client: SmtpClient<TcpStream>,
        server_name: &str,
        cancellation: &CancellationToken,
        diagnostics: &Diagnostics<'_>,
    ) -> Result<(SmtpClient<TlsStream<TcpStream>>, EhloResponse<String>), RecipientOutcome> {
        let mut client = smtp::start_tls(
            client,
            &self.connector,
            server_name,
            cancellation,
            diagnostics,
        )
        .await?;
        // RFC 3207 §4.2 discards the capabilities announced in cleartext.
        let capabilities = smtp::ehlo(
            &mut client,
            self.ehlo_name.as_ref(),
            cancellation,
            diagnostics,
        )
        .await?;
        Ok((client, capabilities))
    }
}

async fn transact<S: AsyncRead + AsyncWrite + Unpin>(
    mut client: SmtpClient<S>,
    capabilities: EhloResponse<String>,
    batch: DeliveryBatch<'_>,
    diagnostics: &Diagnostics<'_>,
) -> CandidateOutcome {
    if let Err(failure) = smtp::capability_check(&capabilities, &batch) {
        quit(&mut client).await;
        return CandidateOutcome::Incompatible(failure);
    }
    CandidateOutcome::Recipients(
        smtp::deliver(batch, diagnostics, ready(Ok((client, capabilities)))).await,
    )
}
