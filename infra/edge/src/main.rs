//! Edge service for mail protocol connections.

mod compute;
mod config;
mod imap;
mod jmap;
mod jmap_tls;
mod routing;
mod sign_in;
mod smtp;
mod tls;

use std::future::Future;

use anyhow::{Context, Result};
use axum::http::HeaderValue;
use haku_protocol::smtp::SessionConfig;
use tokio::net::{TcpListener, TcpStream};

use crate::{
    compute::Compute,
    config::Config,
    routing::Routes,
    tls::{Certificates, RELOAD_INTERVAL},
};

#[tokio::main]
async fn main() -> Result<()> {
    let config = Config::read()?;
    config.logging.install()?;
    let certificates = Certificates::load(config.certificate_files)
        .context("cannot load HAKU_TLS_CERTIFICATE and HAKU_TLS_KEY")?;
    let tls = certificates.acceptor()?;
    tokio::spawn(certificates.watch(RELOAD_INTERVAL));
    let compute = Compute::new(config.compute_url, config.edge_secret);
    let routes = Routes::new(compute.clone());
    refresh_routes_on_hangup(routes.clone())?;
    tokio::spawn(routing::signal_routing_changes(compute.clone()));
    let max_message_size = config.max_message_size;
    let session = SessionConfig {
        hostname: config.hostname,
        max_message_size,
    };
    let smtp = TcpListener::bind(config.smtp_bind)
        .await
        .context("cannot listen on HAKU_EDGE_SMTP_BIND")?;
    let imap = TcpListener::bind(config.imap_bind)
        .await
        .context("cannot listen on HAKU_EDGE_IMAP_BIND")?;
    let imap_tls = TcpListener::bind(config.imap_tls_bind)
        .await
        .context("cannot listen on HAKU_EDGE_IMAP_TLS_BIND")?;
    let jmap_listener = TcpListener::bind(config.jmap_bind)
        .await
        .context("cannot listen on HAKU_EDGE_JMAP_BIND")?;
    let origin = HeaderValue::from_str(&config.jmap_origin)
        .context("HAKU_EDGE_JMAP_ORIGIN must be a valid header value")?;
    let jmap_tls = tls.clone();
    let smtp_tls = tls.clone();
    tokio::spawn(accept(
        smtp,
        "SMTP",
        move |stream, peer: std::net::SocketAddr| {
            let routes = routes.clone();
            let session = session.clone();
            let tls = smtp_tls.clone();
            async move { smtp::serve(stream, peer.ip().to_canonical(), session, &routes, &tls).await }
        },
    ));
    let limits = sign_in::SignInLimits::default();
    let jmap = axum::serve(
        jmap_tls::JmapTlsListener::new(jmap_listener, jmap_tls),
        jmap::router(compute.clone(), origin, limits.clone())
            .into_make_service_with_connect_info::<jmap_tls::Peer>(),
    );
    let plain_compute = compute.clone();
    let plain_limits = limits.clone();
    let plain_tls = tls.clone();
    tokio::spawn(accept(
        imap,
        "IMAP",
        move |stream, peer: std::net::SocketAddr| {
            let compute = plain_compute.clone();
            let limits = plain_limits.clone();
            let tls = plain_tls.clone();
            async move {
                imap::serve(
                    stream,
                    &compute,
                    peer.ip(),
                    &limits,
                    max_message_size,
                    &tls,
                    false,
                )
                .await
            }
        },
    ));
    tokio::spawn(accept(
        imap_tls,
        "IMAPS",
        move |stream, peer: std::net::SocketAddr| {
            let compute = compute.clone();
            let limits = limits.clone();
            let tls = tls.clone();
            async move {
                imap::serve(
                    stream,
                    &compute,
                    peer.ip(),
                    &limits,
                    max_message_size,
                    &tls,
                    true,
                )
                .await
            }
        },
    ));
    jmap.await.context("JMAP listener failed")?;
    Ok(())
}

/// Accepts connections forever, serving each in its own task.
async fn accept<F, S>(listener: TcpListener, protocol: &'static str, serve: S)
where
    S: Fn(TcpStream, std::net::SocketAddr) -> F,
    F: Future<Output = std::io::Result<()>> + Send + 'static,
{
    loop {
        let (stream, peer) = match listener.accept().await {
            Ok(connection) => connection,
            Err(error) => {
                tracing::warn!(event = "connection.accept_failed", %error, protocol, "cannot accept a connection");
                continue;
            }
        };
        let connection = serve(stream, peer);
        tokio::spawn(async move {
            if let Err(error) = connection.await {
                tracing::debug!(event = "connection.failed", %error, protocol, "connection ended with an error");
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
            tracing::info!(
                event = "routing.cache_refresh",
                "refreshing the routing cache"
            );
            routes.refresh();
        }
    });
    Ok(())
}
