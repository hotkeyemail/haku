//! Checks that each local service listener accepts connections.

use std::{
    net::{SocketAddr, TcpStream},
    time::Duration,
};

/// Maximum time to wait for each local listener to accept a TCP connection,
/// keeping a multi-port Compose health check well within its 10s timeout.
const CONNECT_TIMEOUT: Duration = Duration::from_secs(2);

fn main() -> Result<(), Box<dyn std::error::Error>> {
    for address in std::env::args().skip(1) {
        let address: SocketAddr = address.parse()?;
        TcpStream::connect_timeout(&address, CONNECT_TIMEOUT)?;
    }
    Ok(())
}
