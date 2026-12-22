/*
 * Copyright 2026 Ronny Trommer <ronny@no42.org>
 * SPDX-License-Identifier: MIT
 */

//! The seam between the client and the protocol families.
//! The client knows only this module. Each family sits behind one `match` arm.

use crate::net::Network;
#[cfg(any(feature = "quake", feature = "goldsrc", feature = "source"))]
use crate::net::Socket;
use crate::{Error, Event, Status};
#[cfg(feature = "battleye")]
use std::sync::{Arc, OnceLock};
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
    #[cfg(feature = "battleye")]
    BattlEye,
}

/// A ready way to run one command on one server. Made by `Protocol::open`.
pub(crate) enum Link {
    #[cfg(feature = "quake")]
    Quake(&'static crate::quake::dialect::Dialect, Socket),
    #[cfg(feature = "goldsrc")]
    GoldSrc(Socket),
    #[cfg(feature = "source")]
    Source(crate::source::Session),
    #[cfg(feature = "battleye")]
    BattlEye(crate::battleye::session::Link),
}

/// A connection the client keeps between two commands. Opaque to the client.
/// Only the Source family keeps one. Without it, nothing can make a value of it.
pub(crate) enum Kept {
    #[cfg(feature = "source")]
    Source(crate::source::Session),
}

/// A command the server will read as given. Made by `Protocol::request`.
pub(crate) struct Request {
    /// Empty for BattlEye, whose session sends the password at login.
    #[cfg(any(feature = "quake", feature = "goldsrc", feature = "source"))]
    pub password: Vec<u8>,
    pub command: Vec<u8>,
}

#[cfg(feature = "battleye")]
impl Request {
    /// A request that carries `command` and no password.
    pub(crate) fn command_only(command: &str) -> Request {
        Request {
            #[cfg(any(feature = "quake", feature = "goldsrc", feature = "source"))]
            password: Vec::new(),
            command: command.as_bytes().to_vec(),
        }
    }
}

#[derive(Debug, PartialEq)]
pub(crate) enum Reply {
    Text(String),
    /// The server rejected the password for good. The client latches.
    BadPassword,
    /// The server refused for a reason that can end without a new client:
    /// no password set, a ban, a missing privilege, or a rejection that the server
    /// also gives for causes that pass, as a QuakeWorld server does.
    /// `Error::Auth`, no latch.
    #[cfg(any(feature = "quake", feature = "goldsrc", feature = "source"))]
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
            #[cfg(feature = "battleye")]
            Link::BattlEye(link) => link.command(request, deadline).await,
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
            // The client's `Session` keeps the BattlEye session.
            #[cfg(feature = "battleye")]
            Link::BattlEye(_) => None,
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

/// What a family keeps for the whole life of a client, shared by all its clones
/// and event streams. Opaque to the client. Only BattlEye keeps anything.
#[derive(Default)]
pub(crate) struct Session {
    /// Made on first use, for the client's one target.
    #[cfg(feature = "battleye")]
    battleye: OnceLock<Arc<crate::battleye::session::Session>>,
}

#[cfg(feature = "battleye")]
impl Session {
    /// The BattlEye session with `target`. Made on the first call, which starts nothing.
    /// Every later call returns it. Its target cannot differ: all clones of a client
    /// share one server description, and only the test-only `with_network` could give
    /// another network.
    fn battleye(&self, target: &Target<'_>) -> &Arc<crate::battleye::session::Session> {
        self.battleye.get_or_init(|| {
            let Target {
                network,
                host,
                port,
                password,
            } = *target;
            let session =
                crate::battleye::session::Session::new(network.clone(), host, port, password);
            Arc::new(session)
        })
    }
}

/// Where the lines a server pushes come from.
pub(crate) enum Pushed {
    /// This game pushes nothing.
    #[cfg(any(feature = "quake", feature = "goldsrc", feature = "source"))]
    Never,
    /// This game pushes lines, but the client cannot reach a server.
    #[cfg(feature = "battleye")]
    Ended,
    #[cfg(feature = "battleye")]
    BattlEye(crate::battleye::session::Events),
}

impl Pushed {
    /// The next event, or `None` once no event can come. Never returns for `Never`.
    pub(crate) async fn next(&mut self) -> Option<Event> {
        match self {
            #[cfg(any(feature = "quake", feature = "goldsrc", feature = "source"))]
            Pushed::Never => std::future::pending().await,
            #[cfg(feature = "battleye")]
            Pushed::Ended => None,
            #[cfg(feature = "battleye")]
            Pushed::BattlEye(events) => events.next().await,
        }
    }
}

/// A game's public status query. Copy, so an exchange can take it into its task.
#[cfg(any(feature = "quake", feature = "goldsrc", feature = "source"))]
#[derive(Clone, Copy)]
pub(crate) enum Query {
    #[cfg(feature = "quake")]
    Quake(&'static crate::quake::dialect::Dialect),
    #[cfg(feature = "goldsrc")]
    GoldSrc,
    #[cfg(feature = "source")]
    Source,
}

#[cfg(any(feature = "quake", feature = "goldsrc", feature = "source"))]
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
    #[cfg(any(feature = "quake", feature = "goldsrc", feature = "source"))]
    Query(Query),
    /// The answer to a console command. It needs the password and takes a turn as a command.
    #[cfg(feature = "battleye")]
    Command {
        command: &'static str,
        parse: fn(&str) -> Result<Status, Error>,
    },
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
            #[cfg(feature = "battleye")]
            Protocol::BattlEye => crate::battleye::request(password, command),
        }
    }

    /// Readies one command and sends nothing the server acts on.
    /// Takes `kept` when the server has not closed it, otherwise opens anew.
    /// Resolves the host name. A name that does not resolve is `Error::Timeout`.
    /// A game with a session in the background uses the one in `session`, starts it,
    /// and waits until a session is up or the password is refused.
    /// It fails at once with `Error::Io` while the session's last login attempt failed
    /// because the local system refused a socket operation.
    /// While the server stays silent or unreachable this never returns, so the caller bounds it.
    pub(crate) async fn open(
        self,
        target: &Target<'_>,
        kept: Option<Kept>,
        session: &Session,
    ) -> Result<Link, Error> {
        // A datagram family never keeps a connection, so it never gets one here.
        // `session` is in the match, so a build without the family that uses it
        // still uses it.
        match (self, kept, session) {
            #[cfg(feature = "quake")]
            (Protocol::Quake(d), ..) => Ok(Link::Quake(
                d,
                target.network.open(target.host, target.port).await?,
            )),
            #[cfg(feature = "goldsrc")]
            (Protocol::GoldSrc, ..) => Ok(Link::GoldSrc(
                target.network.open(target.host, target.port).await?,
            )),
            #[cfg(feature = "source")]
            (Protocol::Source, kept, _) => {
                let kept = kept.map(|Kept::Source(session)| session);
                let session =
                    crate::source::open(target.network, target.host, target.port, kept).await?;
                Ok(Link::Source(session))
            }
            // The session task opens its own sockets. The link is ready once a session
            // is up or the password is refused, so the command goes out at once.
            #[cfg(feature = "battleye")]
            (Protocol::BattlEye, _, session) => {
                let mut link = session.battleye(target).link();
                link.ready().await?;
                Ok(Link::BattlEye(link))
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
            #[cfg(feature = "battleye")]
            Protocol::BattlEye => StatusSource::Command {
                command: "players",
                parse: crate::battleye::players::parse,
            },
        }
    }

    /// The lines the server pushes. Uses the game's session in `session`, and
    /// starts nothing. `target` is `None` for an address the client cannot use.
    /// A stream of a game that pushes lines ends at once then.
    pub(crate) fn events(self, target: Option<&Target<'_>>, session: &Session) -> Pushed {
        // Both are in the match, so a build without the family that uses them
        // still uses them.
        match (self, target, session) {
            #[cfg(feature = "quake")]
            (Protocol::Quake(_), ..) => Pushed::Never,
            #[cfg(feature = "goldsrc")]
            (Protocol::GoldSrc, ..) => Pushed::Never,
            #[cfg(feature = "source")]
            (Protocol::Source, ..) => Pushed::Never,
            #[cfg(feature = "battleye")]
            (Protocol::BattlEye, Some(target), session) => {
                Pushed::BattlEye(session.battleye(target).events())
            }
            #[cfg(feature = "battleye")]
            (Protocol::BattlEye, None, _) => Pushed::Ended,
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
            #[cfg(feature = "battleye")]
            Protocol::BattlEye => crate::battleye::quote(value),
        }
    }
}
