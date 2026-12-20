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
use std::time::Duration;
use tokio::sync::{Mutex, mpsc};
use tokio::time::{Instant, sleep};

/// A network with one scripted server. Every `open` gives a socket of its own.
pub(crate) fn fake() -> (Network, FakeServer) {
    let (to_server, requests) = mpsc::unbounded_channel();
    let open_delay = Arc::new(std::sync::Mutex::new(Duration::ZERO));
    (
        Network::Fake(FakeNetwork {
            to_server,
            open_delay: open_delay.clone(),
        }),
        FakeServer {
            requests,
            #[cfg(feature = "quake")]
            open_delay,
        },
    )
}

#[derive(Clone)]
pub(crate) struct FakeNetwork {
    to_server: mpsc::UnboundedSender<Request>,
    /// How long `open` takes, like a slow name lookup.
    open_delay: Arc<std::sync::Mutex<Duration>>,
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
    /// Only the Quake client tests make opens slow.
    #[cfg(feature = "quake")]
    open_delay: Arc<std::sync::Mutex<Duration>>,
}

impl FakeServer {
    /// Makes every later `open` on the client network take `delay`. Starts at zero.
    #[cfg(feature = "quake")]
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
