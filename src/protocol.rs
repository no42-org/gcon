/*
 * Copyright 2026 Ronny Trommer <ronny@no42.org>
 * SPDX-License-Identifier: MIT
 */

//! The seam between the client and the protocol families.
//! The client knows only this module. Each family sits behind one `match` arm.

use crate::net::Socket;
use crate::{Error, Status};
use std::time::Duration;

/// How to talk to one game. Copy, so an exchange can take it into its task.
#[derive(Clone, Copy)]
pub(crate) enum Protocol {
    #[cfg(feature = "quake")]
    Quake(&'static crate::quake::dialect::Dialect),
    #[cfg(feature = "goldsrc")]
    GoldSrc,
}

/// A command the server will read as given. Made by `Protocol::request`.
pub(crate) struct Request {
    pub password: Vec<u8>,
    pub command: Vec<u8>,
}

#[derive(Debug, PartialEq)]
pub(crate) enum Reply {
    Text(String),
    /// The server rejected the password. The client latches.
    BadPassword,
    /// The server refused for a reason that can end without a new client:
    /// no password set, a ban, a missing privilege. `Error::Auth`, no latch.
    Refused,
}

impl Protocol {
    /// Checks and encodes a command. `Error::Auth` for an empty password.
    /// `Error::Invalid` for input the game cannot take. Sends nothing.
    pub(crate) fn request(self, password: &str, command: &str) -> Result<Request, Error> {
        match self {
            #[cfg(feature = "quake")]
            Protocol::Quake(d) => crate::quake::request(d, password, command),
            #[cfg(feature = "goldsrc")]
            Protocol::GoldSrc => crate::goldsrc::request(password, command),
        }
    }

    /// Runs one command on `socket` and closes it. `deadline` counts from the first send.
    pub(crate) async fn command(
        self,
        socket: Socket,
        request: Request,
        deadline: Duration,
    ) -> Result<Reply, Error> {
        match self {
            #[cfg(feature = "quake")]
            Protocol::Quake(d) => crate::quake::command(socket, d, request, deadline).await,
            #[cfg(feature = "goldsrc")]
            Protocol::GoldSrc => crate::goldsrc::command(socket, request, deadline).await,
        }
    }

    /// How long one status attempt may take, from its first send.
    pub(crate) fn status_wait(self) -> Duration {
        match self {
            // One request, one reply.
            #[cfg(feature = "quake")]
            Protocol::Quake(_) => Duration::from_millis(500),
            // Up to four round trips. This is the client's whole status deadline,
            // so a GoldSrc query gets one attempt.
            #[cfg(feature = "goldsrc")]
            Protocol::GoldSrc => Duration::from_secs(2),
        }
    }

    /// Runs one status query on `socket` and closes it. Ends `wait` after the first send.
    pub(crate) async fn status(self, socket: Socket, wait: Duration) -> Result<Status, Error> {
        match self {
            #[cfg(feature = "quake")]
            Protocol::Quake(d) => crate::quake::status(socket, d, wait).await,
            #[cfg(feature = "goldsrc")]
            Protocol::GoldSrc => crate::goldsrc::status(socket, wait).await,
        }
    }

    /// `value` as one console argument, or `Error::Invalid`.
    pub(crate) fn quote(self, value: &str) -> Result<String, Error> {
        match self {
            #[cfg(feature = "quake")]
            Protocol::Quake(d) => crate::quake::quote(d, value),
            #[cfg(feature = "goldsrc")]
            Protocol::GoldSrc => crate::goldsrc::quote(value),
        }
    }
}
