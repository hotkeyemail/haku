//! Edge service for mail protocol connections.

mod compute;
mod config;
mod jmap;
mod smtp;

use anyhow::{Context, Result};
use axum::http::HeaderValue;
use haku_protocol::smtp::SessionConfig;
use tokio::net::TcpListener;

use crate::{compute::Compute, config::Config};

#[tokio::main]
async fn main() -> Result<()> {
    tracing_subscriber::fmt().init();
    let config = Config::read()?;
    let compute = Compute::new(config.compute_url, config.edge_secret);
    let session = SessionConfig {
        hostname: config.hostname,
        max_message_size: config.max_message_size,
    };
    let smtp_listener = TcpListener::bind(config.smtp_bind)
        .await
        .context("cannot listen on HAKU_EDGE_SMTP_BIND")?;
    let jmap_listener = TcpListener::bind(config.jmap_bind)
        .await
        .context("cannot listen on HAKU_EDGE_JMAP_BIND")?;
    let origin = HeaderValue::from_str(&config.jmap_origin)
        .context("HAKU_EDGE_JMAP_ORIGIN must be a valid header value")?;
    let jmap = axum::serve(jmap_listener, jmap::router(compute.clone(), origin));
    tokio::select! {
        result = jmap => result.context("JMAP HTTP server failed"),
        () = accept_smtp(&smtp_listener, &compute, &session) => Ok(()),
    }
}

/// Accepts SMTP connections until the process ends.
async fn accept_smtp(listener: &TcpListener, compute: &Compute, session: &SessionConfig) {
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
        tokio::spawn(async move {
            if let Err(error) = smtp::serve(stream, session, &compute).await {
                tracing::debug!(%error, "SMTP connection ended with an error");
            }
        });
    }
}
