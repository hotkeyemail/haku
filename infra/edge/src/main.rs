//! Edge service for mail protocol connections.

mod compute;
mod config;
mod imap;
mod smtp;

use std::future::Future;

use anyhow::{Context, Result};
use haku_protocol::smtp::SessionConfig;
use tokio::net::{TcpListener, TcpStream};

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
    let smtp = TcpListener::bind(config.smtp_bind)
        .await
        .context("cannot listen on HAKU_EDGE_SMTP_BIND")?;
    let imap = TcpListener::bind(config.imap_bind)
        .await
        .context("cannot listen on HAKU_EDGE_IMAP_BIND")?;
    let smtp_compute = compute.clone();
    tokio::spawn(accept(smtp, "SMTP", move |stream| {
        let compute = smtp_compute.clone();
        let session = session.clone();
        async move { smtp::serve(stream, session, &compute).await }
    }));
    accept(imap, "IMAP", move |stream| {
        let compute = compute.clone();
        async move { imap::serve(stream, &compute).await }
    })
    .await;
    Ok(())
}

/// Accepts connections forever, serving each in its own task.
async fn accept<F, S>(listener: TcpListener, protocol: &'static str, serve: S)
where
    S: Fn(TcpStream) -> F,
    F: Future<Output = std::io::Result<()>> + Send + 'static,
{
    loop {
        let (stream, _peer) = match listener.accept().await {
            Ok(connection) => connection,
            Err(error) => {
                tracing::warn!(%error, protocol, "cannot accept a connection");
                continue;
            }
        };
        let connection = serve(stream);
        tokio::spawn(async move {
            if let Err(error) = connection.await {
                tracing::debug!(%error, protocol, "connection ended with an error");
            }
        });
    }
}
