//! Edge service for mail protocol connections.

mod compute;
mod config;
mod smtp;
mod tls;

use anyhow::{Context, Result};
use haku_protocol::smtp::SessionConfig;

use crate::{
    compute::Compute,
    config::Config,
    tls::{Certificates, RELOAD_INTERVAL},
};

#[tokio::main]
async fn main() -> Result<()> {
    tracing_subscriber::fmt().init();
    let config = Config::read()?;
    let certificates = Certificates::load(config.certificate_files)
        .context("cannot load HAKU_TLS_CERTIFICATE and HAKU_TLS_KEY")?;
    let tls = certificates.acceptor()?;
    tokio::spawn(certificates.watch(RELOAD_INTERVAL));
    let compute = Compute::new(config.compute_url, config.edge_secret);
    let session = SessionConfig {
        hostname: config.hostname,
        max_message_size: config.max_message_size,
    };
    let listener = tokio::net::TcpListener::bind(config.smtp_bind)
        .await
        .context("cannot listen on HAKU_EDGE_SMTP_BIND")?;
    loop {
        let (stream, _peer) = match listener.accept().await {
            Ok(connection) => connection,
            Err(error) => {
                tracing::warn!(%error, "cannot accept an SMTP connection");
                continue;
            }
        };
        let compute = compute.clone();
        let session = session.clone();
        let tls = tls.clone();
        tokio::spawn(async move {
            if let Err(error) = smtp::serve(stream, session, &compute, &tls).await {
                tracing::debug!(%error, "SMTP connection ended with an error");
            }
        });
    }
}
