//! Edge service for mail protocol connections.

mod compute;
mod config;
mod routing;
mod smtp;
mod tls;

use anyhow::{Context, Result};
use haku_protocol::smtp::SessionConfig;

use crate::{
    compute::Compute,
    config::Config,
    routing::Routes,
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
    let routes = Routes::new(Compute::new(config.compute_url, config.edge_secret));
    refresh_routes_on_hangup(routes.clone())?;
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
        let routes = routes.clone();
        let session = session.clone();
        let tls = tls.clone();
        tokio::spawn(async move {
            if let Err(error) = smtp::serve(stream, session, &routes, &tls).await {
                tracing::debug!(%error, "SMTP connection ended with an error");
            }
        });
    }
}

/// Refreshes the routing cache on SIGHUP, sent after a routing change, such as a domain moving to another instance.
fn refresh_routes_on_hangup(routes: Routes) -> Result<()> {
    let mut hangups = tokio::signal::unix::signal(tokio::signal::unix::SignalKind::hangup())
        .context("cannot listen for SIGHUP")?;
    tokio::spawn(async move {
        while hangups.recv().await.is_some() {
            tracing::info!("refreshing the routing cache");
            routes.refresh();
        }
    });
    Ok(())
}
