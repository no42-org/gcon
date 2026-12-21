/*
 * Copyright 2026 Ronny Trommer <ronny@no42.org>
 * SPDX-License-Identifier: MIT
 */

//! Waiting for datagrams and collecting a command reply, for every family.

use crate::Error;
use crate::net::Socket;
#[cfg(any(feature = "quake", feature = "goldsrc"))]
use crate::protocol::Reply;
use std::time::Duration;
use tokio::time::{Instant, timeout_at};

/// Silence that ends an RCON reply. The protocols do not mark the last datagram.
#[cfg(any(feature = "quake", feature = "goldsrc", feature = "source"))]
pub(crate) const QUIET: Duration = Duration::from_millis(100);
/// The largest joined command reply, in bytes. Bounds memory for a server that never stops.
pub(crate) const MAX_REPLY: usize = 1 << 20;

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

/// How a command reply ended.
#[cfg(any(feature = "quake", feature = "goldsrc"))]
pub(crate) enum Collected {
    /// The joined text, after the quiet period.
    Text(Vec<u8>),
    /// A datagram ended the reply with this result.
    Done(Reply),
}

/// Collects reply text until no datagram arrives for `QUIET`.
/// `read` takes each datagram and appends its text, if any, to the text so far.
/// `Some(reply)` from `read` ends the reply at once with that result, and an
/// error ends it with that error.
/// `Error::Timeout` if nothing arrives by `by`, or datagrams keep arriving until `by`.
/// `Error::Protocol` above 1 MiB.
#[cfg(any(feature = "quake", feature = "goldsrc"))]
pub(crate) async fn collect(
    socket: &Socket,
    by: Instant,
    mut read: impl FnMut(Vec<u8>, &mut Vec<u8>) -> Result<Option<Reply>, Error>,
) -> Result<Collected, Error> {
    let mut bytes = Vec::new();
    let mut next_by = by;
    loop {
        match recv_by(socket, next_by).await? {
            Some(datagram) => {
                if let Some(reply) = read(datagram, &mut bytes)? {
                    return Ok(Collected::Done(reply));
                }
                if bytes.len() > MAX_REPLY {
                    return Err(Error::Protocol);
                }
                next_by = (Instant::now() + QUIET).min(by);
            }
            // `next_by` is below `by` only after a datagram, so this is the
            // quiet period ending the reply. At `by` the reply is still
            // running, or never began.
            None if next_by < by => return Ok(Collected::Text(bytes)),
            None => return Err(Error::Timeout),
        }
    }
}
