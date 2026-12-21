/*
 * Copyright 2026 Ronny Trommer <ronny@no42.org>
 * SPDX-License-Identifier: MIT
 */

//! The seam between the client and the protocol families.
//! The client knows only this module. Each family sits behind one `match` arm.

use crate::net::{Network, Socket};
use crate::{Error, Status};
use std::time::Duration;

/// How to talk to one game. Copy, so an exchange can take it into its task.
#[derive(Clone, Copy)]
pub(crate) enum Protocol {
    #[cfg(feature = "quake")]
    Quake(&'static crate::quake::dialect::Dialect),
    #[cfg(feature = "goldsrc")]
    GoldSrc,
    #[cfg(feature = "source")]
    Source,
}

/// A ready way to run one command on one server. Made by `Protocol::open`.
pub(crate) enum Link {
    #[cfg(feature = "quake")]
    Quake(&'static crate::quake::dialect::Dialect, Socket),
    #[cfg(feature = "goldsrc")]
    GoldSrc(Socket),
    #[cfg(feature = "source")]
    Source(crate::source::Session),
}

/// A connection the client keeps between two commands. Opaque to the client.
/// Only the Source family keeps one. Without it, nothing can make a value of it.
pub(crate) enum Kept {
    #[cfg(feature = "source")]
    Source(crate::source::Session),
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

impl Link {
    /// Runs one command. `deadline` counts from the first send.
    pub(crate) async fn command(
        &mut self,
        request: Request,
        deadline: Duration,
    ) -> Result<Reply, Error> {
        match self {
            #[cfg(feature = "quake")]
            Link::Quake(d, socket) => crate::quake::command(socket, d, request, deadline).await,
            #[cfg(feature = "goldsrc")]
            Link::GoldSrc(socket) => crate::goldsrc::command(socket, request, deadline).await,
            #[cfg(feature = "source")]
            Link::Source(session) => session.command(request, deadline).await,
        }
    }

    /// The connection to keep for the next command, if this link has one
    /// and it is in step with the server.
    pub(crate) fn into_kept(self) -> Option<Kept> {
        match self {
            // A datagram socket is cheap to open again, and a fresh local port
            // drops late datagrams of the last exchange.
            #[cfg(feature = "quake")]
            Link::Quake(..) => None,
            #[cfg(feature = "goldsrc")]
            Link::GoldSrc(_) => None,
            #[cfg(feature = "source")]
            Link::Source(session) => session.into_kept().map(Kept::Source),
        }
    }
}

/// The server a client talks to and how to reach it.
pub(crate) struct Target<'a> {
    pub network: &'a Network,
    pub host: &'a str,
    pub port: u16,
    pub password: &'a str,
}

/// A game's public status query. Copy, so an exchange can take it into its task.
#[derive(Clone, Copy)]
pub(crate) enum Query {
    #[cfg(feature = "quake")]
    Quake(&'static crate::quake::dialect::Dialect),
    #[cfg(feature = "goldsrc")]
    GoldSrc,
    #[cfg(feature = "source")]
    Source,
}

impl Query {
    /// How long one attempt may take, from its first send.
    pub(crate) fn wait(self) -> Duration {
        match self {
            // One request, one reply.
            #[cfg(feature = "quake")]
            Query::Quake(_) => Duration::from_millis(500),
            // Up to four round trips. This is the client's whole status deadline,
            // so a GoldSrc query gets one attempt.
            #[cfg(feature = "goldsrc")]
            Query::GoldSrc => Duration::from_secs(2),
            // Like GoldSrc: up to four round trips, one attempt.
            #[cfg(feature = "source")]
            Query::Source => Duration::from_secs(2),
        }
    }

    /// Runs one query on `socket` and closes it. Ends `wait` after the first send.
    pub(crate) async fn run(self, socket: Socket, wait: Duration) -> Result<Status, Error> {
        match self {
            #[cfg(feature = "quake")]
            Query::Quake(d) => crate::quake::status(socket, d, wait).await,
            #[cfg(feature = "goldsrc")]
            Query::GoldSrc => crate::goldsrc::status(socket, wait).await,
            #[cfg(feature = "source")]
            Query::Source => crate::source::status(socket, wait).await,
        }
    }
}

/// How a game reports its status.
pub(crate) enum StatusSource {
    /// A public query on a socket of its own.
    Query(Query),
}

impl Protocol {
    /// Checks and encodes a command. `Error::Auth` for an empty password.
    /// `Error::Invalid` for input the game cannot take. Sends nothing.
    pub(crate) fn request(self, target: &Target<'_>, command: &str) -> Result<Request, Error> {
        let password = target.password;
        match self {
            #[cfg(feature = "quake")]
            Protocol::Quake(d) => crate::quake::request(d, password, command),
            #[cfg(feature = "goldsrc")]
            Protocol::GoldSrc => crate::goldsrc::request(password, command),
            #[cfg(feature = "source")]
            Protocol::Source => crate::source::request(password, command),
        }
    }

    /// Readies one command and sends nothing the server acts on.
    /// Takes `kept` when the server has not closed it, otherwise opens anew.
    /// Resolves the host name. A name that does not resolve is `Error::Timeout`.
    pub(crate) async fn open(self, target: &Target<'_>, kept: Option<Kept>) -> Result<Link, Error> {
        let Target {
            network,
            host,
            port,
            ..
        } = *target;
        // A datagram family never keeps a connection, so it never gets one here.
        match (self, kept) {
            #[cfg(feature = "quake")]
            (Protocol::Quake(d), _) => Ok(Link::Quake(d, network.open(host, port).await?)),
            #[cfg(feature = "goldsrc")]
            (Protocol::GoldSrc, _) => Ok(Link::GoldSrc(network.open(host, port).await?)),
            #[cfg(feature = "source")]
            (Protocol::Source, kept) => {
                let kept = kept.map(|Kept::Source(session)| session);
                let session = crate::source::open(network, host, port, kept).await?;
                Ok(Link::Source(session))
            }
        }
    }

    /// How this game reports its status.
    pub(crate) fn status_source(self) -> StatusSource {
        match self {
            #[cfg(feature = "quake")]
            Protocol::Quake(d) => StatusSource::Query(Query::Quake(d)),
            #[cfg(feature = "goldsrc")]
            Protocol::GoldSrc => StatusSource::Query(Query::GoldSrc),
            #[cfg(feature = "source")]
            Protocol::Source => StatusSource::Query(Query::Source),
        }
    }

    /// `value` as one console argument, or `Error::Invalid`.
    pub(crate) fn quote(self, value: &str) -> Result<String, Error> {
        match self {
            #[cfg(feature = "quake")]
            Protocol::Quake(d) => crate::quake::quote(d, value),
            #[cfg(feature = "goldsrc")]
            Protocol::GoldSrc => crate::goldsrc::quote(value),
            #[cfg(feature = "source")]
            Protocol::Source => crate::source::quote(value),
        }
    }
}
