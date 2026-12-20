/*
 * Copyright 2026 Ronny Trommer <ronny@no42.org>
 * SPDX-License-Identifier: MIT
 */

//! The one place where the crate touches the network.
//!
//! Every exchange with a server uses its own [`Socket`] on a fresh local port.
//! Dropping the socket closes the port, so a late datagram is discarded.

#[cfg(test)]
pub(crate) mod fake;

use crate::Error;
use std::net::SocketAddr;
use tokio::net::{UdpSocket, lookup_host};

#[derive(Clone)]
pub(crate) enum Network {
    Udp,
    #[cfg(test)]
    Fake(fake::FakeNetwork),
}

impl Network {
    /// A socket for one exchange with `host:port`, on a fresh local port.
    /// Resolves the host name on every call and prefers its first IPv4 address.
    /// A name that does not resolve is `Error::Timeout`.
    pub(crate) async fn open(&self, host: &str, port: u16) -> Result<Socket, Error> {
        match self {
            Network::Udp => {
                let addr = resolve(host, port).await?;
                let local = if addr.is_ipv4() {
                    "0.0.0.0:0"
                } else {
                    "[::]:0"
                };
                let socket = UdpSocket::bind(local).await?;
                socket.connect(addr).await?;
                Ok(Socket::Udp(socket))
            }
            #[cfg(test)]
            Network::Fake(network) => Ok(Socket::Fake(network.open(host, port).await)),
        }
    }
}

/// The address of `host:port`, preferring the first IPv4 address of the name.
/// A name that does not resolve is `Error::Timeout`.
async fn resolve(host: &str, port: u16) -> Result<SocketAddr, Error> {
    // Any resolver failure means the name is unusable, so it is a timeout.
    let addrs: Vec<_> = lookup_host((host, port))
        .await
        .map_err(|_| Error::Timeout)?
        .collect();
    // Most engines in scope listen on IPv4 only, while names such as
    // `localhost` often resolve to IPv6 first.
    addrs
        .iter()
        .find(|addr| addr.is_ipv4())
        .or(addrs.first())
        .copied()
        .ok_or(Error::Timeout)
}

pub(crate) enum Socket {
    Udp(UdpSocket),
    #[cfg(test)]
    Fake(fake::FakeSocket),
}

impl Socket {
    /// Sends one datagram to the server this socket is connected to.
    pub(crate) async fn send(&self, datagram: &[u8]) -> Result<(), Error> {
        match self {
            Socket::Udp(socket) => {
                socket.send(datagram).await?;
                Ok(())
            }
            #[cfg(test)]
            Socket::Fake(socket) => socket.send(datagram),
        }
    }

    /// The next datagram from the server, whole, up to 65535 bytes.
    pub(crate) async fn recv(&self) -> Result<Vec<u8>, Error> {
        match self {
            Socket::Udp(socket) => {
                let mut buf = vec![0u8; 65535];
                let n = socket.recv(&mut buf).await?;
                buf.truncate(n);
                Ok(buf)
            }
            #[cfg(test)]
            Socket::Fake(socket) => Ok(socket.recv().await),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::fake::fake;
    use super::*;

    #[tokio::test(start_paused = true)]
    #[should_panic(expected = "within an hour")]
    async fn fake_server_gives_up_on_a_datagram_nobody_sends() {
        let (_net, mut server) = fake();
        server.request().await;
    }

    #[tokio::test(start_paused = true)]
    async fn fake_round_trip() {
        let (net, mut server) = fake();
        let socket = net.open("10.0.0.5", 27960).await.unwrap();
        socket.send(b"ping").await.unwrap();
        let request = server.request().await;
        assert_eq!(
            (
                request.bytes.as_slice(),
                request.host.as_str(),
                request.port
            ),
            (&b"ping"[..], "10.0.0.5", 27960)
        );
        assert!(request.reply(b"pong"));
        assert_eq!(socket.recv().await.unwrap(), b"pong");
    }

    #[tokio::test(start_paused = true)]
    async fn fake_sockets_do_not_share_replies() {
        let (net, mut server) = fake();
        let a = net.open("h", 1).await.unwrap();
        let b = net.open("h", 1).await.unwrap();
        a.send(b"a").await.unwrap();
        let from_a = server.request().await;
        drop(a);
        assert!(!from_a.reply(b"late"));
        b.send(b"b").await.unwrap();
        assert!(server.request().await.reply(b"for b"));
        assert_eq!(b.recv().await.unwrap(), b"for b");
    }

    #[tokio::test]
    async fn udp_round_trip_on_loopback() {
        let server = tokio::net::UdpSocket::bind("127.0.0.1:0").await.unwrap();
        let port = server.local_addr().unwrap().port();
        let socket = Network::Udp.open("127.0.0.1", port).await.unwrap();
        socket.send(b"ping").await.unwrap();
        let mut buf = [0u8; 16];
        let (n, from) = server.recv_from(&mut buf).await.unwrap();
        assert_eq!(&buf[..n], b"ping");
        server.send_to(b"pong", from).await.unwrap();
        assert_eq!(socket.recv().await.unwrap(), b"pong");
    }

    #[tokio::test]
    async fn unresolvable_host_is_a_timeout() {
        assert!(matches!(
            Network::Udp.open("no-such-host.invalid", 27960).await,
            Err(Error::Timeout)
        ));
    }
}
