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
use tokio::sync::{Mutex, mpsc};
use tokio::time::Instant;

/// A network with one scripted server. Every `open` gives a socket of its own.
pub(crate) fn fake() -> (Network, FakeServer) {
    let (to_server, requests) = mpsc::unbounded_channel();
    (
        Network::Fake(FakeNetwork { to_server }),
        FakeServer { requests },
    )
}

#[derive(Clone)]
pub(crate) struct FakeNetwork {
    to_server: mpsc::UnboundedSender<Request>,
}

impl FakeNetwork {
    pub(super) fn open(&self, host: &str, port: u16) -> FakeSocket {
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
}

impl FakeServer {
    /// Waits for the next datagram any client socket sends.
    pub(crate) async fn request(&mut self) -> Request {
        self.requests
            .recv()
            .await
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
