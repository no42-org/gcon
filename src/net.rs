/*
 * Copyright 2026 Ronny Trommer <ronny@no42.org>
 * SPDX-License-Identifier: MIT
 */

//! The one place where the crate touches the network.
//!
//! Every exchange with a server uses its own [`Socket`] on a fresh local port.
//! Dropping the socket closes the port, so a late datagram is discarded.
//! A TCP session holds one [`Stream`] instead. Dropping it closes the connection.

#[cfg(test)]
pub(crate) mod fake;

use crate::Error;
use std::net::SocketAddr;
#[cfg(feature = "source")]
use tokio::io::{AsyncReadExt, AsyncWriteExt};
#[cfg(feature = "source")]
use tokio::net::TcpStream;
use tokio::net::{UdpSocket, lookup_host};

#[derive(Clone)]
pub(crate) enum Network {
    /// The operating system's UDP and TCP sockets.
    Real,
    #[cfg(test)]
    Fake(fake::FakeNetwork),
}

impl Network {
    /// A socket for one exchange with `host:port`, on a fresh local port.
    /// Resolves the host name on every call and prefers its first IPv4 address.
    /// A name that does not resolve is `Error::Timeout`.
    pub(crate) async fn open(&self, host: &str, port: u16) -> Result<Socket, Error> {
        match self {
            Network::Real => {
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

    /// A TCP connection to `host:port`. Resolves the host name and prefers its first IPv4 address.
    /// A name that does not resolve, and a refused or unreachable server, are `Error::Timeout`.
    #[cfg(feature = "source")]
    pub(crate) async fn connect(&self, host: &str, port: u16) -> Result<Stream, Error> {
        match self {
            Network::Real => {
                let stream = TcpStream::connect(resolve(host, port).await?).await?;
                // Commands are small and the session waits for each answer.
                stream.set_nodelay(true)?;
                Ok(Stream::Tcp(stream))
            }
            #[cfg(test)]
            Network::Fake(network) => Ok(Stream::Fake(network.connect(host, port).await?)),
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

/// One TCP connection to a server. Dropping it closes the connection.
#[cfg(feature = "source")]
pub(crate) enum Stream {
    Tcp(TcpStream),
    #[cfg(test)]
    Fake(fake::FakeStream),
}

#[cfg(feature = "source")]
impl Stream {
    /// Sends all of `bytes`. A connection the server closed or reset is `Error::Timeout`.
    pub(crate) async fn send(&mut self, bytes: &[u8]) -> Result<(), Error> {
        match self {
            Stream::Tcp(stream) => Ok(stream.write_all(bytes).await?),
            #[cfg(test)]
            Stream::Fake(stream) => stream.send(bytes),
        }
    }

    /// The next bytes from the server, at least one.
    /// `Ok(None)` once the server has closed or reset the connection.
    pub(crate) async fn recv(&mut self) -> Result<Option<Vec<u8>>, Error> {
        match self {
            Stream::Tcp(stream) => {
                let mut buf = vec![0u8; 4096];
                match stream.read(&mut buf).await {
                    Ok(0) => Ok(None),
                    Ok(n) => {
                        buf.truncate(n);
                        Ok(Some(buf))
                    }
                    Err(err) if is_closed_by_peer(&err) => Ok(None),
                    Err(err) => Err(err.into()),
                }
            }
            #[cfg(test)]
            Stream::Fake(stream) => Ok(stream.recv().await),
        }
    }

    /// Whether the connection can carry a new exchange: still open, and nothing unread.
    /// Does not wait, so it sees only what the runtime has already noticed.
    /// A close that happened a moment ago can go unseen.
    pub(crate) fn is_idle(&mut self) -> bool {
        match self {
            // A byte that arrives is consumed here, which is fine: the connection is then
            // not idle, and the caller discards it.
            Stream::Tcp(stream) => matches!(
                stream.try_read(&mut [0u8; 1]),
                Err(err) if err.kind() == std::io::ErrorKind::WouldBlock
            ),
            #[cfg(test)]
            Stream::Fake(stream) => stream.is_idle(),
        }
    }
}

#[cfg(feature = "source")]
fn is_closed_by_peer(err: &std::io::Error) -> bool {
    use std::io::ErrorKind::*;
    matches!(err.kind(), ConnectionReset | ConnectionAborted | BrokenPipe)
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
        let socket = Network::Real.open("127.0.0.1", port).await.unwrap();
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
            Network::Real.open("no-such-host.invalid", 27960).await,
            Err(Error::Timeout)
        ));
    }
}

#[cfg(all(test, feature = "source"))]
mod stream_tests {
    use super::fake::fake;
    use super::*;
    use std::time::Duration;
    use tokio::io::{AsyncReadExt, AsyncWriteExt};
    use tokio::net::TcpListener;

    #[tokio::test(start_paused = true)]
    async fn fake_stream_round_trip() {
        let (net, mut server) = fake();
        let mut stream = net.connect("10.0.0.5", 27015).await.unwrap();
        stream.send(b"ab").await.unwrap();
        let mut connection = server.connection().await;
        assert_eq!(
            (connection.host.as_str(), connection.port),
            ("10.0.0.5", 27015)
        );
        assert_eq!(connection.received().await.bytes, b"ab");
        assert!(connection.send(b"cd"));
        assert_eq!(stream.recv().await.unwrap(), Some(b"cd".to_vec()));
    }

    #[tokio::test(start_paused = true)]
    async fn fake_stream_keeps_the_read_boundaries() {
        let (net, mut server) = fake();
        let mut stream = net.connect("h", 1).await.unwrap();
        let connection = server.connection().await;
        connection.send(b"a");
        connection.send(b"b");
        assert_eq!(stream.recv().await.unwrap(), Some(b"a".to_vec()));
        assert_eq!(stream.recv().await.unwrap(), Some(b"b".to_vec()));
    }

    #[tokio::test(start_paused = true)]
    async fn closed_by_the_server_reads_none() {
        let (net, mut server) = fake();
        let mut stream = net.connect("h", 1).await.unwrap();
        server.connection().await.close();
        assert_eq!(stream.recv().await.unwrap(), None);
        assert_eq!(stream.recv().await.unwrap(), None);
    }

    #[tokio::test(start_paused = true)]
    async fn send_after_the_server_closed_is_a_timeout() {
        let (net, mut server) = fake();
        let mut stream = net.connect("h", 1).await.unwrap();
        server.connection().await.close();
        assert_eq!(stream.send(b"x").await, Err(Error::Timeout));
    }

    #[tokio::test(start_paused = true)]
    async fn idle_means_open_and_nothing_unread() {
        let (net, mut server) = fake();
        let mut stream = net.connect("h", 1).await.unwrap();
        let connection = server.connection().await;
        assert!(stream.is_idle());
        connection.send(b"x");
        assert!(!stream.is_idle());
        // The unread bytes stay readable.
        assert_eq!(stream.recv().await.unwrap(), Some(b"x".to_vec()));
        assert!(stream.is_idle());
        connection.close();
        assert!(!stream.is_idle());
    }

    #[tokio::test(start_paused = true)]
    async fn dropping_the_stream_closes_it() {
        let (net, mut server) = fake();
        let stream = net.connect("h", 1).await.unwrap();
        let connection = server.connection().await;
        assert!(!connection.is_closed());
        drop(stream);
        assert!(connection.is_closed());
        assert!(!connection.send(b"late"));
    }

    #[tokio::test(start_paused = true)]
    async fn refused_connection_is_a_timeout() {
        let (net, mut server) = fake();
        server.refuse_connections();
        assert!(matches!(net.connect("h", 1).await, Err(Error::Timeout)));
        assert!(server.try_connection().is_none());
    }

    #[tokio::test(start_paused = true)]
    async fn slow_connect_waits_for_the_open_delay() {
        let (net, mut server) = fake();
        server.set_open_delay(Duration::from_secs(3));
        let start = tokio::time::Instant::now();
        net.connect("h", 1).await.unwrap();
        assert_eq!(start.elapsed(), Duration::from_secs(3));
        assert!(server.try_connection().is_some());
    }

    #[tokio::test(start_paused = true)]
    #[should_panic(expected = "within an hour")]
    async fn fake_server_gives_up_on_a_connection_nobody_opens() {
        let (_net, mut server) = fake();
        server.connection().await;
    }

    /// Polls `is_idle` until it equals `want`, for at most 2 s.
    async fn idle_becomes(stream: &mut Stream, want: bool) -> bool {
        for _ in 0..200 {
            if stream.is_idle() == want {
                return true;
            }
            tokio::time::sleep(Duration::from_millis(10)).await;
        }
        false
    }

    #[tokio::test]
    async fn tcp_stream_round_trip_close_and_refusal() {
        // Real sockets can hang on a regression, so the whole test has one bound.
        tokio::time::timeout(Duration::from_secs(5), async {
            let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
            let port = listener.local_addr().unwrap().port();
            let mut stream = Network::Real.connect("127.0.0.1", port).await.unwrap();
            let (mut server, _) = listener.accept().await.unwrap();

            stream.send(b"ping").await.unwrap();
            let mut buf = [0u8; 4];
            server.read_exact(&mut buf).await.unwrap();
            assert_eq!(&buf, b"ping");
            server.write_all(b"pong").await.unwrap();
            assert_eq!(stream.recv().await.unwrap(), Some(b"pong".to_vec()));
            assert!(stream.is_idle());

            server.write_all(b"more").await.unwrap();
            assert!(idle_becomes(&mut stream, false).await);
            drop(server);
            // The close follows whatever bytes are left. `is_idle` may have taken the first.
            while stream.recv().await.unwrap().is_some() {}
            assert_eq!(stream.recv().await.unwrap(), None);
            assert!(idle_becomes(&mut stream, false).await);

            let unused = TcpListener::bind("127.0.0.1:0").await.unwrap();
            let free = unused.local_addr().unwrap().port();
            drop(unused);
            assert!(matches!(
                Network::Real.connect("127.0.0.1", free).await,
                Err(Error::Timeout)
            ));
        })
        .await
        .expect("the round trip ends within 5 s");
    }
}
