//! TLS listener for JMAP, preserving the client address for rate limiting.

use std::{net::SocketAddr, sync::Arc, time::Duration};

use axum::{
    extract::connect_info::Connected,
    serve::{IncomingStream, Listener},
};
use tokio::{
    net::TcpListener,
    sync::{Semaphore, mpsc},
};
use tokio_rustls::{TlsAcceptor, server::TlsStream};

/// Maximum handshakes and completed connections waiting for the HTTP server.
const MAX_PENDING: usize = 128;
/// Time allowed for a client to complete its TLS handshake.
const HANDSHAKE_TIMEOUT: Duration = Duration::from_secs(10);
/// Delay before retrying `accept` after a transient OS error (e.g. file descriptor exhaustion).
const ACCEPT_RETRY_DELAY: Duration = Duration::from_secs(1);

/// Accepts TLS connections independently so a slow handshake cannot block other clients.
pub(crate) struct JmapTlsListener {
    listener: TcpListener,
    slots: Arc<Semaphore>,
    tls: TlsAcceptor,
    pending: mpsc::Receiver<(TlsStream<tokio::net::TcpStream>, SocketAddr)>,
    ready: mpsc::Sender<(TlsStream<tokio::net::TcpStream>, SocketAddr)>,
}

impl JmapTlsListener {
    pub(crate) fn new(listener: TcpListener, tls: TlsAcceptor) -> Self {
        let (ready, pending) = mpsc::channel(MAX_PENDING);
        Self {
            listener,
            slots: Arc::new(Semaphore::new(MAX_PENDING)),
            tls,
            pending,
            ready,
        }
    }
    fn spawn_handshake(&self, stream: tokio::net::TcpStream, peer: SocketAddr) {
        let Ok(slot) = Arc::clone(&self.slots).try_acquire_owned() else {
            tracing::debug!(
                event = "jmap_tls.handshakes_saturated",
                "too many pending JMAP TLS handshakes"
            );
            return;
        };
        let tls = self.tls.clone();
        let ready = self.ready.clone();
        tokio::spawn(async move {
            let _slot = slot;
            match tokio::time::timeout(HANDSHAKE_TIMEOUT, tls.accept(stream)).await {
                Ok(Ok(stream)) => {
                    if ready.send((stream, peer)).await.is_err() {
                        tracing::debug!(
                            event = "jmap_tls.listener_stopped",
                            "JMAP listener stopped before handshake completed"
                        );
                    }
                }
                Ok(Err(error)) => {
                    tracing::debug!(event = "jmap_tls.handshake_failed", %error, "JMAP TLS handshake failed");
                }
                Err(error) => {
                    tracing::debug!(event = "jmap_tls.handshake_timed_out", %error, "JMAP TLS handshake timed out");
                }
            }
        });
    }
}

impl Listener for JmapTlsListener {
    type Io = TlsStream<tokio::net::TcpStream>;
    type Addr = SocketAddr;

    async fn accept(&mut self) -> (Self::Io, Self::Addr) {
        loop {
            tokio::select! {
                Some(connection) = self.pending.recv() => return connection,
                result = self.listener.accept() => match result {
                    Ok((stream, peer)) => self.spawn_handshake(stream, peer),
                    Err(error) => {
                        tracing::warn!(event = "jmap.accept_failed", %error, "cannot accept a JMAP connection");
                        tokio::time::sleep(ACCEPT_RETRY_DELAY).await;
                    }
                }
            }
        }
    }

    fn local_addr(&self) -> std::io::Result<Self::Addr> {
        self.listener.local_addr()
    }
}

/// The peer address attached to JMAP requests.
#[derive(Clone, Debug)]
pub(crate) struct Peer(pub(crate) SocketAddr);

impl Connected<IncomingStream<'_, JmapTlsListener>> for Peer {
    fn connect_info(stream: IncomingStream<'_, JmapTlsListener>) -> Self {
        Self(*stream.remote_addr())
    }
}

#[cfg(test)]
impl Connected<IncomingStream<'_, TcpListener>> for Peer {
    fn connect_info(stream: IncomingStream<'_, TcpListener>) -> Self {
        Self(*stream.remote_addr())
    }
}
