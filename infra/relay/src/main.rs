//! Run the opt-in Relay for direct-to-MX delivery.

use std::sync::Arc;

use anyhow::{Context, Result};
use haku_relay::{
    destination::{dns::HickoryResolver, random::System},
    service::Relay,
};
use tokio::net::TcpListener;

mod config;

#[tokio::main]
async fn main() -> Result<()> {
    let config = config::Config::read()?;
    config.logging.install()?;
    let resolver = HickoryResolver::from_system().context("initialize Relay DNS")?;
    let relay = Arc::new(
        Relay::new(
            resolver,
            System,
            config.destination,
            config.concurrency,
            config.body_limit,
            config.credential,
            config.hostname.to_string(),
        )
        .context("initialize Relay SMTP (HAKU_RELAY_HOSTNAME)")?,
    );
    let listener = TcpListener::bind(config.bind)
        .await
        .context("bind HAKU_RELAY_BIND")?;
    tracing::info!(
        event = "relay.started",
        bind = %listener.local_addr()?,
        "Relay is listening"
    );
    relay.log_static_routes();
    axum::serve(listener, relay.router())
        .await
        .context("serve Relay HTTP")
}
