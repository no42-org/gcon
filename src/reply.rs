/*
 * Copyright 2026 Ronny Trommer <ronny@no42.org>
 * SPDX-License-Identifier: MIT
 */

//! Waiting for datagrams and collecting a command reply, for every family.

use crate::Error;
use crate::net::Socket;
use std::ops::ControlFlow;
use std::time::Duration;
use tokio::time::{Instant, timeout_at};

/// Silence that ends an RCON reply. The protocols do not mark the last datagram.
pub(crate) const QUIET: Duration = Duration::from_millis(100);
/// The largest joined command reply, in bytes. Bounds memory for a server that never stops.
const MAX_REPLY: usize = 1 << 20;

/// The next datagram, or `None` if none arrives before `at`.
pub(crate) async fn recv_by(socket: &Socket, at: Instant) -> Result<Option<Vec<u8>>, Error> {
    match timeout_at(at, socket.recv()).await {
        Ok(datagram) => datagram.map(Some),
        Err(_) => Ok(None),
    }
}

/// `now + deadline`, without overflow for a huge `deadline`.
pub(crate) fn deadline_at(deadline: Duration) -> Instant {
    // A huge timeout such as `Duration::MAX` overflows `Instant`, so it means "about never".
    let now = Instant::now();
    now.checked_add(deadline)
        .unwrap_or(now + Duration::from_secs(30 * 365 * 24 * 3600))
}

/// Collects reply text until no datagram arrives for `QUIET`.
/// `text_of` looks at each datagram. `Continue` gives its text, or `None` for a
/// datagram that adds none yet. `Break` ends the reply at once with its value.
/// An error from `text_of` ends the reply with that error.
/// `Error::Timeout` if nothing arrives by `by`, or datagrams keep arriving until `by`.
/// `Error::Protocol` above 1 MiB.
pub(crate) async fn collect<B>(
    socket: &Socket,
    by: Instant,
    mut text_of: impl FnMut(Vec<u8>) -> Result<ControlFlow<B, Option<Vec<u8>>>, Error>,
) -> Result<ControlFlow<B, Vec<u8>>, Error> {
    let mut bytes = Vec::new();
    let mut next_by = by;
    loop {
        match recv_by(socket, next_by).await? {
            Some(datagram) => {
                match text_of(datagram)? {
                    ControlFlow::Continue(Some(text)) => bytes.extend_from_slice(&text),
                    ControlFlow::Continue(None) => {}
                    ControlFlow::Break(value) => return Ok(ControlFlow::Break(value)),
                }
                if bytes.len() > MAX_REPLY {
                    return Err(Error::Protocol);
                }
                next_by = (Instant::now() + QUIET).min(by);
            }
            // `next_by` is below `by` only after a datagram, so this is the
            // quiet period ending the reply. At `by` the reply is still
            // running, or never began.
            None if next_by < by => return Ok(ControlFlow::Continue(bytes)),
            None => return Err(Error::Timeout),
        }
    }
}
