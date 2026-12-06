//! Checks that each local service listener accepts connections.

use std::{
    net::{SocketAddr, TcpStream},
    time::Duration,
};

fn main() -> Result<(), Box<dyn std::error::Error>> {
    for address in std::env::args().skip(1) {
        let address: SocketAddr = address.parse()?;
        TcpStream::connect_timeout(&address, Duration::from_secs(2))?;
    }
    Ok(())
}
