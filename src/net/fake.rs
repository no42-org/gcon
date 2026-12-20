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
#[cfg(feature = "source")]
use std::collections::VecDeque;
use std::sync::Arc;
#[cfg(feature = "source")]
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
    (
        Network::Fake(FakeNetwork {
            to_server,
            open_delay: open_delay.clone(),
            #[cfg(feature = "source")]
            connections: connections_out,
            #[cfg(feature = "source")]
            refusing: refusing.clone(),
        }),
        FakeServer {
            requests,
            #[cfg(any(feature = "quake", feature = "source"))]
            open_delay,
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
    #[cfg(feature = "source")]
    connections: mpsc::UnboundedSender<Connection>,
    #[cfg(feature = "source")]
    refusing: Arc<AtomicBool>,
}

impl FakeNetwork {
    pub(super) async fn open(&self, host: &str, port: u16) -> FakeSocket {
        let delay = *self.open_delay.lock().unwrap();
        sleep(delay).await;
        let (back, inbox) = mpsc::unbounded_channel();
        FakeSocket {
            host: host.to_string(),
            port,
            to_server: self.to_server.clone(),
            back,
            inbox: Mutex::new(inbox),
        }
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
        Ok(FakeStream {
            to_server,
            inbox,
            unread: VecDeque::new(),
        })
    }
}

pub(crate) struct FakeSocket {
    host: String,
    port: u16,
    to_server: mpsc::UnboundedSender<Request>,
    back: mpsc::UnboundedSender<Vec<u8>>,
    inbox: Mutex<mpsc::UnboundedReceiver<Vec<u8>>>,
}

impl FakeSocket {
    pub(super) fn send(&self, datagram: &[u8]) -> Result<(), Error> {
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
    pub(super) async fn recv(&self) -> Vec<u8> {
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
    /// Only the Quake and Source client tests make opens slow.
    #[cfg(any(feature = "quake", feature = "source"))]
    open_delay: Arc<std::sync::Mutex<Duration>>,
    #[cfg(feature = "source")]
    connections: mpsc::UnboundedReceiver<Connection>,
    #[cfg(feature = "source")]
    refusing: Arc<AtomicBool>,
}

impl FakeServer {
    /// Makes every later `open` and `connect` on the client network take `delay`. Starts at zero.
    #[cfg(any(feature = "quake", feature = "source"))]
    pub(crate) fn set_open_delay(&self, delay: Duration) {
        *self.open_delay.lock().unwrap() = delay;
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
    back: mpsc::UnboundedSender<Vec<u8>>,
}

impl Request {
    /// Sends a datagram back to the socket this request came from.
    /// Returns false if that socket is closed, as a real late datagram would be dropped.
    pub(crate) fn reply(&self, datagram: &[u8]) -> bool {
        self.back.send(datagram.to_vec()).is_ok()
    }
}

/// The client end of a fake TCP connection. Dropping it closes the connection.
#[cfg(feature = "source")]
pub(crate) struct FakeStream {
    to_server: mpsc::UnboundedSender<Received>,
    inbox: mpsc::UnboundedReceiver<Vec<u8>>,
    /// Reads that `is_idle` took off the inbox. `recv` hands them out first.
    unread: VecDeque<Vec<u8>>,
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
        match self.unread.pop_front() {
            Some(bytes) => Some(bytes),
            None => self.inbox.recv().await,
        }
    }

    pub(super) fn is_idle(&mut self) -> bool {
        if !self.unread.is_empty() {
            return false;
        }
        match self.inbox.try_recv() {
            Err(mpsc::error::TryRecvError::Empty) => true,
            Ok(bytes) => {
                self.unread.push_back(bytes);
                false
            }
            Err(mpsc::error::TryRecvError::Disconnected) => false,
        }
    }
}

/// The server end of one fake TCP connection.
// Task 6 uses these items outside the tests and removes the allow.
#[cfg(feature = "source")]
#[allow(dead_code)]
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
#[allow(dead_code)]
pub(crate) struct Received {
    pub bytes: Vec<u8>,
    pub at: Instant,
}

#[cfg(feature = "source")]
#[allow(dead_code)] // Task 6 removes this allow.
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
#[allow(dead_code)] // Task 6 removes this allow.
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
