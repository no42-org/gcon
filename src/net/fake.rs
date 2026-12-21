/*
 * Copyright 2026 Ronny Trommer <ronny@no42.org>
 * SPDX-License-Identifier: MIT
 */

//! An in-memory network for tests.
//!
//! Channels are not I/O, so under Tokio's paused clock a test sees exact,
//! instant timing, where a real socket would let the clock auto-advance.

use super::Network;
use crate::Error;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::Duration;
use tokio::sync::{Mutex, mpsc};
use tokio::time::{Instant, sleep};

/// A network with one scripted server. Every `open` gives a socket of its own.
pub(crate) fn fake() -> (Network, FakeServer) {
    let (to_server, requests) = mpsc::unbounded_channel();
    #[cfg(feature = "source")]
    let (connections_out, connections) = mpsc::unbounded_channel();
    #[cfg(feature = "source")]
    let refusing = Arc::new(AtomicBool::new(false));
    let open_delay = Arc::new(std::sync::Mutex::new(Duration::ZERO));
    let failing_open = Arc::new(AtomicBool::new(false));
    let failing_send = Arc::new(AtomicBool::new(false));
    let unresolved = Arc::new(AtomicBool::new(false));
    (
        Network::Fake(FakeNetwork {
            to_server,
            open_delay: open_delay.clone(),
            failing_open: failing_open.clone(),
            failing_send: failing_send.clone(),
            unresolved: unresolved.clone(),
            #[cfg(feature = "source")]
            connections: connections_out,
            #[cfg(feature = "source")]
            refusing: refusing.clone(),
        }),
        FakeServer {
            requests,
            #[cfg(any(feature = "quake", feature = "source", feature = "battleye"))]
            open_delay,
            #[cfg(feature = "battleye")]
            failing_open,
            #[cfg(feature = "battleye")]
            failing_send,
            #[cfg(feature = "battleye")]
            unresolved,
            #[cfg(feature = "source")]
            connections,
            #[cfg(feature = "source")]
            refusing,
        },
    )
}

#[derive(Clone)]
pub(crate) struct FakeNetwork {
    to_server: mpsc::UnboundedSender<Request>,
    /// How long `open` and `connect` take, like a slow name lookup.
    open_delay: Arc<std::sync::Mutex<Duration>>,
    /// Whether the next `open` fails like a socket the operating system refuses.
    failing_open: Arc<AtomicBool>,
    /// Whether the next `send` on any socket fails like one the operating system refuses.
    failing_send: Arc<AtomicBool>,
    /// Whether every `open` fails like a name that does not resolve.
    unresolved: Arc<AtomicBool>,
    #[cfg(feature = "source")]
    connections: mpsc::UnboundedSender<Connection>,
    #[cfg(feature = "source")]
    refusing: Arc<AtomicBool>,
}

impl FakeNetwork {
    pub(super) async fn open(&self, host: &str, port: u16) -> Result<FakeSocket, Error> {
        let delay = *self.open_delay.lock().unwrap();
        sleep(delay).await;
        if self.unresolved.load(Ordering::SeqCst) {
            return Err(Error::Timeout);
        }
        if self.failing_open.swap(false, Ordering::SeqCst) {
            return Err(Error::Io(std::io::ErrorKind::PermissionDenied));
        }
        let (back, inbox) = mpsc::unbounded_channel();
        Ok(FakeSocket {
            host: host.to_string(),
            port,
            to_server: self.to_server.clone(),
            failing_send: self.failing_send.clone(),
            back,
            inbox: Mutex::new(inbox),
        })
    }
}

#[cfg(feature = "source")]
impl FakeNetwork {
    pub(super) async fn connect(&self, host: &str, port: u16) -> Result<FakeStream, Error> {
        let delay = *self.open_delay.lock().unwrap();
        sleep(delay).await;
        if self.refusing.load(Ordering::SeqCst) {
            return Err(Error::Timeout);
        }
        let (to_server, from_client) = mpsc::unbounded_channel();
        let (back, inbox) = mpsc::unbounded_channel();
        // A dropped server is a server that never answers.
        let _ = self.connections.send(Connection {
            host: host.to_string(),
            port,
            at: Instant::now(),
            back,
            from_client,
        });
        Ok(FakeStream { to_server, inbox })
    }
}

pub(crate) struct FakeSocket {
    host: String,
    port: u16,
    to_server: mpsc::UnboundedSender<Request>,
    failing_send: Arc<AtomicBool>,
    back: mpsc::UnboundedSender<Result<Vec<u8>, Error>>,
    inbox: Mutex<mpsc::UnboundedReceiver<Result<Vec<u8>, Error>>>,
}

impl FakeSocket {
    pub(super) fn send(&self, datagram: &[u8]) -> Result<(), Error> {
        if self.failing_send.swap(false, Ordering::SeqCst) {
            return Err(Error::Io(std::io::ErrorKind::PermissionDenied));
        }
        let request = Request {
            bytes: datagram.to_vec(),
            at: Instant::now(),
            host: self.host.clone(),
            port: self.port,
            back: self.back.clone(),
        };
        // A dropped server is a server that never answers.
        let _ = self.to_server.send(request);
        Ok(())
    }

    /// Waits forever when no datagram comes. The caller applies timeouts.
    /// An error only after `Request::fail_recv`.
    pub(super) async fn recv(&self) -> Result<Vec<u8>, Error> {
        // `back` lives in this socket, so the channel never closes while we wait.
        self.inbox
            .lock()
            .await
            .recv()
            .await
            .expect("socket holds its own sender")
    }
}

pub(crate) struct FakeServer {
    requests: mpsc::UnboundedReceiver<Request>,
    /// Only the Quake and Source client tests and the BattlEye session tests make opens slow.
    #[cfg(any(feature = "quake", feature = "source", feature = "battleye"))]
    open_delay: Arc<std::sync::Mutex<Duration>>,
    /// Only the BattlEye tests make an open fail.
    #[cfg(feature = "battleye")]
    failing_open: Arc<AtomicBool>,
    /// Only the BattlEye session tests make a send fail.
    #[cfg(feature = "battleye")]
    failing_send: Arc<AtomicBool>,
    /// Only the BattlEye tests make a name unresolved.
    #[cfg(feature = "battleye")]
    unresolved: Arc<AtomicBool>,
    #[cfg(feature = "source")]
    connections: mpsc::UnboundedReceiver<Connection>,
    #[cfg(feature = "source")]
    refusing: Arc<AtomicBool>,
}

impl FakeServer {
    /// Makes every later `open` and `connect` on the client network take `delay`. Starts at zero.
    #[cfg(any(feature = "quake", feature = "source", feature = "battleye"))]
    pub(crate) fn set_open_delay(&self, delay: Duration) {
        *self.open_delay.lock().unwrap() = delay;
    }

    /// Makes the next `open` on the client network fail with `Error::Io(PermissionDenied)`,
    /// like a socket the operating system refuses. Later opens work again.
    #[cfg(feature = "battleye")]
    pub(crate) fn fail_next_open(&self) {
        self.failing_open.store(true, Ordering::SeqCst);
    }

    /// Makes the next `send` on any socket of the client network fail with
    /// `Error::Io(PermissionDenied)`, without a datagram. Later sends work again.
    #[cfg(feature = "battleye")]
    pub(crate) fn fail_next_send(&self) {
        self.failing_send.store(true, Ordering::SeqCst);
    }

    /// Makes every `open` on the client network fail with `Error::Timeout`, like a
    /// name that does not resolve, while `unresolved` is true. Starts at false.
    #[cfg(feature = "battleye")]
    pub(crate) fn set_unresolved(&self, unresolved: bool) {
        self.unresolved.store(unresolved, Ordering::SeqCst);
    }

    /// Waits for the next datagram any client socket sends.
    /// Panics after an hour of test time, so a test that waits for a datagram
    /// nobody sends fails by name instead of hanging.
    pub(crate) async fn request(&mut self) -> Request {
        tokio::time::timeout(Duration::from_secs(3600), self.requests.recv())
            .await
            .expect("a client sends a datagram within an hour")
            .expect("a client network is alive")
    }

    /// A datagram that is already waiting, without waiting for one.
    pub(crate) fn try_request(&mut self) -> Option<Request> {
        self.requests.try_recv().ok()
    }
}

pub(crate) struct Request {
    pub bytes: Vec<u8>,
    /// When the client sent it.
    pub at: Instant,
    pub host: String,
    pub port: u16,
    back: mpsc::UnboundedSender<Result<Vec<u8>, Error>>,
}

impl Request {
    /// Sends a datagram back to the socket this request came from.
    /// Returns false if that socket is closed, as a real late datagram would be dropped.
    pub(crate) fn reply(&self, datagram: &[u8]) -> bool {
        self.back.send(Ok(datagram.to_vec())).is_ok()
    }

    /// Makes one `recv` on the socket this request came from fail with
    /// `Error::Io(PermissionDenied)`, after the datagrams sent to it so far.
    /// Returns false if that socket is closed.
    #[cfg(feature = "battleye")]
    pub(crate) fn fail_recv(&self) -> bool {
        let denied = Error::Io(std::io::ErrorKind::PermissionDenied);
        self.back.send(Err(denied)).is_ok()
    }
}

/// The client end of a fake TCP connection. Dropping it closes the connection.
#[cfg(feature = "source")]
pub(crate) struct FakeStream {
    to_server: mpsc::UnboundedSender<Received>,
    inbox: mpsc::UnboundedReceiver<Vec<u8>>,
}

#[cfg(feature = "source")]
impl FakeStream {
    pub(super) fn send(&self, bytes: &[u8]) -> Result<(), Error> {
        self.to_server
            .send(Received {
                bytes: bytes.to_vec(),
                at: Instant::now(),
            })
            .map_err(|_| Error::Timeout)
    }

    /// Waits forever while the server is open and silent. The caller applies timeouts.
    pub(super) async fn recv(&mut self) -> Option<Vec<u8>> {
        self.inbox.recv().await
    }

    /// Like the TCP stream, drops a read that has arrived.
    pub(super) fn is_idle(&mut self) -> bool {
        matches!(self.inbox.try_recv(), Err(mpsc::error::TryRecvError::Empty))
    }
}

/// The server end of one fake TCP connection.
#[cfg(feature = "source")]
pub(crate) struct Connection {
    pub host: String,
    pub port: u16,
    /// When the client connected.
    pub at: Instant,
    back: mpsc::UnboundedSender<Vec<u8>>,
    from_client: mpsc::UnboundedReceiver<Received>,
}

/// One write the client made.
#[cfg(feature = "source")]
pub(crate) struct Received {
    pub bytes: Vec<u8>,
    pub at: Instant,
}

#[cfg(feature = "source")]
impl FakeServer {
    /// Waits for the next connection a client opens.
    /// Panics after an hour of test time, so a test that waits for a connection
    /// nobody opens fails by name instead of hanging.
    pub(crate) async fn connection(&mut self) -> Connection {
        tokio::time::timeout(Duration::from_secs(3600), self.connections.recv())
            .await
            .expect("a client opens a connection within an hour")
            .expect("a client network is alive")
    }

    /// A connection that is already waiting, without waiting for one.
    pub(crate) fn try_connection(&mut self) -> Option<Connection> {
        self.connections.try_recv().ok()
    }

    /// Makes every later `connect` fail like a refused connection.
    pub(crate) fn refuse_connections(&self) {
        self.refusing.store(true, Ordering::SeqCst);
    }
}

#[cfg(feature = "source")]
impl Connection {
    /// Waits for the next bytes the client sends.
    /// Panics after an hour of test time, so a test that waits for bytes
    /// nobody sends fails by name instead of hanging.
    pub(crate) async fn received(&mut self) -> Received {
        tokio::time::timeout(Duration::from_secs(3600), self.from_client.recv())
            .await
            .expect("the client sends bytes within an hour")
            .expect("the client keeps the connection open")
    }

    /// Bytes that are already waiting, without waiting for any.
    pub(crate) fn try_received(&mut self) -> Option<Received> {
        self.from_client.try_recv().ok()
    }

    /// Sends bytes to the client as one read.
    /// Returns false if the client closed the connection.
    pub(crate) fn send(&self, bytes: &[u8]) -> bool {
        self.back.send(bytes.to_vec()).is_ok()
    }

    /// Closes the connection from the server side.
    pub(crate) fn close(self) {}

    /// Whether the client has closed the connection.
    pub(crate) fn is_closed(&self) -> bool {
        self.back.is_closed()
    }
}
