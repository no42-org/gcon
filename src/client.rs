/*
 * Copyright 2026 Ronny Trommer <ronny@no42.org>
 * SPDX-License-Identifier: MIT
 */

//! The public client: ordering, pacing, deadlines and the password latch.

use crate::net::Network;
#[cfg(any(feature = "quake", feature = "goldsrc", feature = "source"))]
use crate::protocol::Query;
use crate::protocol::{self, Kept, Link, Protocol, Pushed, Reply, StatusSource, Target};
use crate::{Error, Game, Status};
use std::fmt;
use std::future::Future;
use std::net::Ipv6Addr;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::Duration;
use tokio::sync::{Mutex, watch};
use tokio::time::{Instant, sleep_until, timeout};

const DEFAULT_TIMEOUT: Duration = Duration::from_secs(5);
/// Status query attempts stop once the next one could not end this long after the first send.
#[cfg(any(feature = "quake", feature = "goldsrc", feature = "source"))]
const STATUS_DEADLINE: Duration = Duration::from_secs(2);

/// A handle to one game server. Cheap to clone. Keep one per server and clone it.
///
/// For a BattlEye game all clones share one session, kept by a task on the Tokio runtime
/// of its first use. If that runtime shuts down while a clone or an event stream lives on,
/// commands return `Error::Timeout` at once and `Events::next` never returns.
///
/// All calls on a client and its clones run one at a time, in call order.
/// Each waits a minimum gap after the previous send to the server:
/// the game's command gap before a command, its status gap before a status query.
#[derive(Clone)]
pub struct Client {
    server: Arc<Server>,
    timeout: Duration,
    network: Network,
    /// Calls take turns through this lock, in call order.
    turn: Arc<Mutex<Turn>>,
    /// Set once the server rejects the password. Then no command is sent again.
    /// Set while holding the turn and read again once a turn comes, so the lock orders it.
    latched: Arc<AtomicBool>,
    /// The running status query, or `None` when none runs.
    status_query: Arc<std::sync::Mutex<Option<PendingStatus>>>,
    /// What the game's family keeps for the life of the client and its event streams.
    session: Arc<protocol::Session>,
}

/// What a call learns from the calls before it.
#[derive(Default)]
struct Turn {
    /// The time of the last send or failed open.
    last_send: Option<Instant>,
    /// The connection the last command left for the next one.
    kept: Option<Kept>,
}

/// Where a status query's result appears. Holds `None` until the query ends.
type PendingStatus = watch::Receiver<Option<Result<Status, Error>>>;

/// What `Client::new` was given.
struct Server {
    game: Game,
    /// As given, for `Debug`.
    address: String,
    /// The host and port, or why `address` cannot be used.
    target: Result<(String, u16), &'static str>,
    password: String,
}

impl Client {
    /// Does no network I/O and never fails. Works without a Tokio runtime.
    /// `address` is an IP address or host name, with an optional port.
    /// Without a port the game's default port is used.
    /// A malformed address or password is reported by the first call that needs it.
    /// A Quake-family password must be printable ASCII without a space, `"`, `//` or `/*`.
    /// Games on the Quake 3 engine also refuse `%`.
    /// [`Game::QuakeWorldMvdsv`] is the exception and takes any password of
    /// characters up to U+00FF.
    /// A GoldSrc password may hold any character but `"`, a line break or a NUL.
    /// A Source password may hold any character but a NUL, up to 1010 bytes.
    /// A Source command is 1 to 510 bytes without a control character.
    /// A BattlEye password is 1 to 32 bytes without a control character.
    /// A BattlEye command is 1 to 1,391 bytes without a control character.
    /// Arma 3 and DayZ have no default port. Give the `RConPort` from `BEServer_x64.cfg`,
    /// or every call is `Error::Invalid`.
    pub fn new(game: Game, address: &str, password: &str) -> Client {
        Client {
            server: Arc::new(Server {
                game,
                address: address.to_string(),
                target: parse_address(address, game.profile().default_port),
                password: password.to_string(),
            }),
            timeout: DEFAULT_TIMEOUT,
            network: Network::Real,
            turn: Arc::default(),
            latched: Arc::default(),
            status_query: Arc::default(),
            session: Arc::default(),
        }
    }

    /// Replaces the timeout of 5 seconds for this handle and its later clones.
    /// For commands it is the reply deadline, counted from the send.
    /// For commands and status it also bounds opening the socket or the Source connection,
    /// which resolves the host name.
    /// For a BattlEye game it bounds the wait for a login in the same way, before the send.
    /// A login attempt sends its packet twice, a second apart. Attempts start 5 seconds
    /// apart, the same as the default timeout, so a call whose first login attempt gets
    /// no answer to either packet cannot use the next one and returns `Error::Timeout`.
    /// The next call finds the session up if the second attempt worked.
    /// Call it before cloning: clones made earlier keep their timeout.
    pub fn with_timeout(self, timeout: Duration) -> Client {
        Client { timeout, ..self }
    }

    #[cfg(test)]
    pub(crate) fn with_network(self, network: Network) -> Client {
        Client { network, ..self }
    }

    /// Runs one console command and returns its output.
    ///
    /// The command is sent at most once and never retried.
    /// `Error::Timeout` means no complete reply was seen. The command may still have run.
    ///
    /// Quake-family and GoldSrc servers do not mark the end of a reply, so the output
    /// ends after 100 ms without a datagram. Output that pauses longer is cut, and the
    /// call still returns `Ok`.
    /// A reply whose last datagram arrives within 100 ms of the timeout is a `Timeout` too.
    ///
    /// A Source reply ends at the server's answer to an end marker, which the client
    /// sends after the first reply packet.
    /// A command that answers and then closes the connection or goes silent, such as
    /// `changelevel`, returns its text so far.
    /// A long reply that is still arriving at the timeout is cut the same way, and the
    /// call returns `Ok` with the part that came.
    /// A server that never answers the marker makes every command take the whole
    /// timeout, so `with_timeout` bounds how long such a command holds the client.
    /// For Source, `Error::Timeout` means no reply packet came.
    /// The connection is kept between commands. When it is lost, the next command
    /// opens a new one and sends the password again.
    ///
    /// For a BattlEye game the client keeps a session in the background.
    /// It logs in with the first command, status call or event, and logs in again
    /// whenever the session is lost.
    /// When no session is up, a command waits for the session's next login before it
    /// is sent. The client's timeout bounds that wait, as it bounds opening a Source
    /// connection. A command whose wait times out is `Error::Timeout` and was not sent.
    /// When the local system refused a socket operation for the last login attempt,
    /// the command is `Error::Io` at once and was not sent, as for the other families.
    /// The command's own timeout then counts from its send.
    /// A command that gets no complete answer in time is `Error::Timeout`, ends the
    /// session and is not sent again.
    /// A command sent to a server that restarted within the last 36 seconds can be
    /// lost that way.
    /// A refused login latches like a rejected password.
    /// A server with RCon off is silent, so a command to it is `Error::Timeout`.
    ///
    /// `Error::Auth` means the server rejected the password, has none set, or the
    /// password is empty. `command` also returns `Error::Auth` when the server
    /// has banned the address, or when the address lacks the privilege to use RCON (GoldSrc).
    /// A rejected password latches the client and its clones:
    /// every later command returns `Error::Auth` without sending anything.
    /// The latch never clears. Make a new `Client` after the password is fixed.
    /// A GoldSrc server bans an address for good after a few wrong passwords in a row.
    /// ReHLDS and Valve's HLDS count them per address and port, and gcon uses a new
    /// local port for each exchange, so gcon alone does not reach that limit.
    /// A NAT may keep one port, so the latch still makes gcon send a rejected
    /// password only once.
    /// A Source server without a password answers like a wrong password, so it latches too.
    /// A ban, a missing privilege, a stale challenge (GoldSrc `Bad challenge.`) or a
    /// Quake-family or GoldSrc server without a password does not latch.
    /// Neither does a Source server that closes the connection right after the password,
    /// as it does for a banned address.
    /// Neither does a QuakeWorld server that rejects the password: MVDSV gives the same
    /// answer to a command above its rcon limit, which all senders to the server share,
    /// and to a clock that is more than 60 seconds off.
    /// The next command asks the server again.
    /// Output that looks like the server's rejection line also latches,
    /// because the protocol cannot tell the two apart.
    /// For the Quake family, QuakeWorld excepted, that is a reply whose whole text is the line.
    /// For GoldSrc it is a reply whose first datagram starts with the line
    /// `Bad rcon_password.`. Such a rejection counts even if the reply then
    /// times out or holds a broken datagram.
    /// Source answers the password apart from any output, so output never latches there.
    /// `Error::Protocol` means the server sent something unexpected, such as the
    /// GoldSrc reject packet for a stale challenge, after which nothing ran.
    /// A Source command that gets `Error::Protocol` may have run.
    /// Nothing latches.
    /// `Error::Invalid` means nothing was sent.
    /// Put every player name through [`Client::quote`] before it goes into `command`.
    ///
    /// Dropping the future before its exchange starts leaves the queue and sends nothing.
    /// Once the exchange has started, it runs to its end even if the future is dropped.
    /// The exchange starts once the socket or connection is open, and for a BattlEye game
    /// once the session is up for the call.
    pub async fn command(&self, command: &str) -> Result<String, Error> {
        self.command_after(self.server.game.profile().pacing, command)
            .await
    }

    /// Runs `command` as `Client::command` does, `gap` after the previous send.
    async fn command_after(&self, gap: Duration, command: &str) -> Result<String, Error> {
        let target = self.target()?;
        let protocol = self.protocol();
        let request = protocol.request(&target, command)?;
        self.check_latch()?;

        let deadline = self.timeout;
        let latched = self.latched.clone();
        let open = |kept: &mut Option<Kept>| protocol.open(&target, kept.take(), &self.session);
        let exchange = move |mut link: Link| async move {
            let result = match link.command(request, deadline).await {
                Ok(Reply::Text(text)) => Ok(text),
                Ok(Reply::BadPassword) => {
                    latched.store(true, Ordering::Relaxed);
                    Err(Error::Auth)
                }
                #[cfg(any(feature = "quake", feature = "goldsrc", feature = "source"))]
                Ok(Reply::Refused) => Err(Error::Auth),
                Err(err) => Err(err),
            };
            (result, link.into_kept())
        };
        // A call queued behind a rejected one finds the latch set once its turn comes.
        self.send_in_turn(gap, || self.check_latch(), open, exchange)
            .await?
            .result
    }

    /// Server name, map, player limit and players.
    ///
    /// Calls made on this client and its clones while a query runs get that query's
    /// result. They send nothing of their own.
    /// The query finishes even if every caller is dropped.
    ///
    /// Most games answer a public query.
    /// It needs no password, and works after a rejected password latched the client.
    /// Each query attempt takes a turn with the commands and waits the game's status gap
    /// after the previous send.
    /// A silent server is asked again while the next attempt can end within 2 seconds
    /// of the first send. A Quake-family attempt waits 500 ms for the reply.
    /// A GoldSrc or Source query needs up to four round trips, so it gets the whole
    /// 2 seconds and one attempt.
    /// A status query leaves the kept Source connection open.
    /// So a call ends within 2 seconds of the first send, plus the time to open each
    /// socket, which the client's timeout bounds. Commands that queue between two
    /// attempts delay the later attempt further.
    /// `Error::Timeout` means no attempt got a reply.
    /// `Error::Auth` means a GoldSrc or Source server answered with text, such as its
    /// ban notice. It is not asked again.
    ///
    /// GoldSrc and Source servers report no ping and no variables.
    /// A Source server that answers the info query but not the players query gives a
    /// status without players, after the whole 2 seconds.
    /// The one made-up entry a CS:GO server sends in place of its players is left out.
    ///
    /// A BattlEye game has no public query, so its status sends `players` as a command.
    /// That needs the password and respects the latch.
    /// It takes a turn and a timeout like any command, and gets one attempt.
    /// It fills only the players' names and pings.
    /// A trailing ` (Lobby)` is removed from a name.
    pub async fn status(&self) -> Result<Status, Error> {
        let (start, mut result) = {
            let mut running = self.status_query.lock().unwrap();
            match running.as_ref() {
                // A closed channel without a result is a query task that panicked.
                Some(result) if result.has_changed().is_ok() => (None, result.clone()),
                _ => {
                    let (send, result) = watch::channel(None);
                    *running = Some(result.clone());
                    (Some(send), result)
                }
            }
        };
        // Spawned outside the lock, so a panic in `spawn` cannot poison it.
        if let Some(send) = start {
            let client = self.clone();
            tokio::spawn(async move {
                let status = client.query_status().await;
                // Cleared before the result goes out, so a caller that sees
                // the result and calls again starts a new query.
                *client.status_query.lock().unwrap() = None;
                send.send_replace(Some(status));
            });
        }
        match result.wait_for(Option::is_some).await {
            Ok(status) => status.clone().expect("wait_for saw a result"),
            Err(_) => Err(Error::Protocol),
        }
    }

    /// The status, the way the game reports it. Waits the status gap, which may
    /// differ from the command gap.
    async fn query_status(&self) -> Result<Status, Error> {
        let gap = self.server.game.profile().status_pacing;
        match self.protocol().status_source() {
            #[cfg(any(feature = "quake", feature = "goldsrc", feature = "source"))]
            StatusSource::Query(query) => self.run_query(gap, query).await,
            #[cfg(feature = "battleye")]
            StatusSource::Command { command, parse } => self
                .command_after(gap, command)
                .await
                .and_then(|text| parse(&text)),
        }
    }

    /// Sends `query` attempts, each `pacing` after the previous send, until one gets
    /// a reply or the next could not end in time. Only `Timeout` is retried.
    #[cfg(any(feature = "quake", feature = "goldsrc", feature = "source"))]
    async fn run_query(&self, pacing: Duration, query: Query) -> Result<Status, Error> {
        let target = self.target()?;
        let wait = query.wait();
        let mut first_send = None;
        loop {
            // A status query has its own socket and leaves the kept connection alone.
            let open = |_: &mut Option<Kept>| target.network.open(target.host, target.port);
            let exchange = |socket| async move { (query.run(socket, wait).await, None) };
            let Sent { at, result } = self.send_in_turn(pacing, || Ok(()), open, exchange).await?;
            let first_send = *first_send.get_or_insert(at);
            let next_ends = at + pacing + wait;
            if result != Err(Error::Timeout) || next_ends > first_send + STATUS_DEADLINE {
                return result;
            }
        }
    }

    /// Quotes `value` so the game reads it as one console argument.
    /// Pass every player name through this before putting it into a command.
    /// Games that drop quotes get the value unchanged, so a value that would split
    /// or change the command there is refused with `Error::Invalid`.
    /// That covers Quake 2 and QuakeWorld. Elite Force, Soldier of Fortune 2 and
    /// Medal of Honor get the same rule, because their quoting is unverified.
    /// BattlEye commands have no known quoting either.
    /// For a BattlEye game a value that is empty or holds whitespace, a control
    /// character, `"` or `;` is refused. Address players by their number there.
    pub fn quote(&self, value: &str) -> Result<String, Error> {
        self.protocol().quote(value)
    }

    /// Lines the server pushes on its own. Starts nothing, and works without a Tokio runtime.
    /// Quake-family, GoldSrc and Source servers push nothing, so `next` never returns.
    /// BattlEye servers push console lines, see [`Events::next`].
    /// For a BattlEye address the client cannot use, `next` returns `None` at once.
    pub fn events(&self) -> Events {
        let target = self.target().ok();
        let pushed = self.protocol().events(target.as_ref(), &self.session);
        Events { pushed }
    }

    fn protocol(&self) -> Protocol {
        self.server.game.profile().protocol
    }

    /// The server to send to, or `Invalid` for an address that cannot be used.
    fn target(&self) -> Result<Target<'_>, Error> {
        let (host, port) = self
            .server
            .target
            .as_ref()
            .map_err(|&why| Error::Invalid(why))?;
        Ok(Target {
            network: &self.network,
            host,
            port: *port,
            password: &self.server.password,
        })
    }

    fn check_latch(&self) -> Result<(), Error> {
        if self.latched.load(Ordering::Relaxed) {
            Err(Error::Auth)
        } else {
            Ok(())
        }
    }

    /// Runs `exchange` on what `open` makes, as this client's next send.
    ///
    /// Waits for the turn, which comes after all earlier calls on this client and its clones.
    /// Then calls `admit`, whose error ends the call with nothing sent.
    /// Then waits until `gap` has passed since the previous send.
    /// Then calls `open` with the connection the last command kept, if any.
    /// `open` takes that connection or leaves it, and sends nothing the server acts on.
    /// It may resolve the host name or wait for a login. An open that takes longer than the client's
    /// timeout is `Error::Timeout`.
    /// A connection that `open` takes leaves the turn at once, before the open runs.
    /// So it is lost when the open fails, times out, or the caller drops the future
    /// during the open.
    /// A failed open counts as a send for pacing, so the next call waits one gap after it.
    /// Dropping the returned future up to here sends nothing.
    /// `exchange` then runs in a task of its own that keeps the turn until it ends,
    /// so it finishes even if the returned future is dropped.
    /// It yields its result and maybe a connection to keep.
    /// `Some` replaces the connection the turn holds. `None` leaves the turn's slot as it is.
    ///
    /// The outer error is the one from `admit`. Otherwise returns the time of the send,
    /// or of the failed open, with the result of the open and the exchange.
    async fn send_in_turn<L, T, O, F>(
        &self,
        gap: Duration,
        admit: impl FnOnce() -> Result<(), Error>,
        open: impl FnOnce(&mut Option<Kept>) -> O,
        exchange: impl FnOnce(L) -> F,
    ) -> Result<Sent<T>, Error>
    where
        T: Send + 'static,
        O: Future<Output = Result<L, Error>>,
        F: Future<Output = (Result<T, Error>, Option<Kept>)> + Send + 'static,
    {
        let mut turn = self.turn.clone().lock_owned().await;
        admit()?;
        if let Some(last_send) = turn.last_send {
            sleep_until(last_send + gap).await;
        }
        let opened = timeout(self.timeout, open(&mut turn.kept))
            .await
            .unwrap_or(Err(Error::Timeout));
        // The exchange sends at once on an open link, so this is the time of the send.
        // A failed open is stamped too, so retries of an unresolvable host keep the gap.
        let sent_at = Instant::now();
        turn.last_send = Some(sent_at);
        let link = match opened {
            Ok(link) => link,
            Err(err) => {
                return Ok(Sent {
                    #[cfg(any(feature = "quake", feature = "goldsrc", feature = "source"))]
                    at: sent_at,
                    result: Err(err),
                });
            }
        };
        let exchange = exchange(link);
        let task = tokio::spawn(async move {
            let (result, kept) = exchange.await;
            // Stored before the turn passes on, so the next command can take it.
            if kept.is_some() {
                turn.kept = kept;
            }
            drop(turn);
            result
        });
        // A panic in the exchange is a bug in reply handling, not the caller's.
        Ok(Sent {
            #[cfg(any(feature = "quake", feature = "goldsrc", feature = "source"))]
            at: sent_at,
            result: task.await.unwrap_or(Err(Error::Protocol)),
        })
    }
}

/// What `send_in_turn` returns once an exchange ran.
struct Sent<T> {
    /// The time of the send, or of the failed open. Only status queries need it.
    #[cfg(any(feature = "quake", feature = "goldsrc", feature = "source"))]
    at: Instant,
    result: Result<T, Error>,
}

impl fmt::Debug for Client {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("Client")
            .field("game", &self.server.game)
            .field("address", &self.server.address)
            .finish()
    }
}

/// Splits `host`, `host:port`, `[ipv6]`, `[ipv6]:port` or a bare IPv6 address.
/// An address without a port gets `default_port`.
/// The error text says why the address cannot be used: it is malformed, or it has
/// no port and the game has no default port.
fn parse_address(address: &str, default_port: Option<u16>) -> Result<(String, u16), &'static str> {
    let (host, port) = split_address(address).ok_or("malformed address")?;
    let port = port
        .or(default_port)
        .ok_or("this game has no default port")?;
    Ok((host.to_string(), port))
}

/// The host and, if given, the port of `address`.
/// `None` for an empty host, a host with whitespace, or a port outside 1 to 65535.
fn split_address(address: &str) -> Option<(&str, Option<u16>)> {
    if address.parse::<Ipv6Addr>().is_ok() {
        return Some((address, None));
    }
    let (host, port) = match address.strip_prefix('[') {
        Some(rest) => {
            let (host, after) = rest.split_once(']')?;
            host.parse::<Ipv6Addr>().ok()?;
            match after {
                "" => (host, None),
                _ => (host, Some(after.strip_prefix(':')?)),
            }
        }
        None => match address.split_once(':') {
            Some((host, port)) => (host, Some(port)),
            None => (address, None),
        },
    };
    if host.is_empty() || host.contains(char::is_whitespace) {
        return None;
    }
    let port = match port {
        None => None,
        // `u16::from_str` accepts a leading `+`, so check the digits first.
        Some(port) if !port.bytes().all(|b| b.is_ascii_digit()) => return None,
        Some(port) => Some(port.parse().ok().filter(|&port| port != 0)?),
    };
    Some((host, port))
}

/// Lines a server pushes on its own, from [`Client::events`].
pub struct Events {
    pushed: Pushed,
}

impl Events {
    /// The next pushed line.
    /// `None` once no line can ever arrive again.
    /// Quake-family, GoldSrc and Source servers push nothing, so for them this never
    /// returns at all.
    ///
    /// BattlEye servers push console lines.
    /// The first `next` on any stream of a client starts its session.
    /// The session lives on while a stream exists, even after the client is dropped.
    /// Each message becomes one event per line. Empty lines are dropped.
    /// The line about the client's own login is among them.
    /// A stream holds 1,024 lines. A reader that falls behind gets `Event::Missed` once,
    /// then the oldest lines still held.
    /// `None` once the server has refused the password, or at once for a password
    /// it cannot take or an address the client cannot use, such as one without a
    /// port for a game that has no default port.
    pub async fn next(&mut self) -> Option<Event> {
        self.pushed.next().await
    }
}

/// Something a server pushed on its own.
#[derive(Debug, Clone, PartialEq, Eq)]
#[non_exhaustive]
pub enum Event {
    /// One line of console output.
    Line(String),
    /// This many lines were dropped because the reader was too slow. The next event is the oldest line still held.
    Missed(u64),
}

#[cfg(all(test, feature = "battleye"))]
mod battleye_tests;

#[cfg(all(test, feature = "quake"))]
mod tests {
    use super::*;
    use crate::net::fake::{FakeServer, Request, fake};
    use tokio::time::sleep;

    const P: &[u8] = b"\xff\xff\xff\xffprint\n";
    fn print(text: &str) -> Vec<u8> {
        [P, text.as_bytes()].concat()
    }

    /// The datagram the client sends for `command` with the password `secret`.
    fn rcon(command: &str) -> Vec<u8> {
        [b"\xff\xff\xff\xffrcon secret ", command.as_bytes()].concat()
    }

    fn ms(n: u64) -> Duration {
        Duration::from_millis(n)
    }

    fn client_with(game: Game, address: &str, password: &str) -> (Client, FakeServer) {
        let (net, server) = fake();
        (
            Client::new(game, address, password).with_network(net),
            server,
        )
    }

    fn client(game: Game) -> (Client, FakeServer) {
        client_with(game, "10.0.0.5", "secret")
    }

    /// Runs `command` and answers its request with `reply`.
    async fn answered(
        client: &Client,
        server: &mut FakeServer,
        command: &str,
        reply: &[u8],
    ) -> (Result<String, Error>, Request) {
        tokio::join!(client.command(command), async {
            let request = server.request().await;
            request.reply(reply);
            request
        })
    }

    /// Spawns one `command` call per entry, in order, each on its own clone.
    fn spawn_all(
        client: &Client,
        commands: &[&'static str],
    ) -> Vec<tokio::task::JoinHandle<Result<String, Error>>> {
        commands
            .iter()
            .map(|&command| {
                let client = client.clone();
                tokio::spawn(async move { client.command(command).await })
            })
            .collect()
    }

    #[test]
    fn addresses() {
        let p = |a| parse_address(a, Some(27960)).ok();
        assert_eq!(p("10.0.0.5"), Some(("10.0.0.5".into(), 27960)));
        assert_eq!(p("10.0.0.5:27961"), Some(("10.0.0.5".into(), 27961)));
        assert_eq!(p("quake-1.lan"), Some(("quake-1.lan".into(), 27960)));
        assert_eq!(p("quake-1.lan:1234"), Some(("quake-1.lan".into(), 1234)));
        assert_eq!(p("[::1]:27961"), Some(("::1".into(), 27961)));
        assert_eq!(p("[::1]"), Some(("::1".into(), 27960)));
        assert_eq!(p("::1"), Some(("::1".into(), 27960)));
        for bad in [
            "",
            " ",
            "10.0.0.5:2796O",
            "host:0",
            "host:99999",
            "host:+80",
            "a b",
            "host:",
            "[::1",
            "[::1]27961",
            "[host]:27960",
            "[10.0.0.5]:27960",
        ] {
            assert_eq!(p(bad), None, "{bad}");
        }
    }

    #[tokio::test(start_paused = true)]
    async fn command_round_trip() {
        let (client, mut server) = client(Game::Quake3);
        let (result, request) = answered(&client, &mut server, "status", &print("ok\n")).await;
        assert_eq!(result, Ok("ok\n".into()));
        assert_eq!(request.bytes, b"\xff\xff\xff\xffrcon secret status");
        assert_eq!((request.host.as_str(), request.port), ("10.0.0.5", 27960));
    }

    #[tokio::test(start_paused = true)]
    async fn commands_run_in_call_order_one_gap_apart() {
        let (client, mut server) = client(Game::Quake3);
        let calls = spawn_all(&client, &["a", "b", "c"]);
        let mut sent = Vec::new();
        for command in ["a", "b", "c"] {
            let request = server.request().await;
            assert_eq!(request.bytes, rcon(command));
            request.reply(&print(""));
            sent.push(request.at);
        }
        assert_eq!(sent[1] - sent[0], ms(1000));
        assert_eq!(sent[2] - sent[1], ms(1000));
        for call in calls {
            assert_eq!(call.await.unwrap(), Ok("".into()));
        }
    }

    #[tokio::test(start_paused = true)]
    async fn pacing_comes_from_the_game() {
        let (client, mut server) = client(Game::Quake2);
        let calls = spawn_all(&client, &["a", "b"]);
        let a = server.request().await;
        a.reply(&print(""));
        let b = server.request().await;
        b.reply(&print(""));
        assert_eq!(b.at - a.at, ms(600));
        for call in calls {
            assert_eq!(call.await.unwrap(), Ok("".into()));
        }
    }

    #[tokio::test(start_paused = true)]
    async fn first_command_is_sent_at_once() {
        let (client, mut server) = client(Game::Quake3);
        let before = Instant::now();
        let _call = spawn_all(&client, &["a"]);
        assert_eq!(server.request().await.at, before);
    }

    #[tokio::test(start_paused = true)]
    async fn gap_counts_from_the_previous_send() {
        let (client, mut server) = client(Game::Quake3);
        let (result, _) = answered(&client, &mut server, "a", &print("")).await;
        assert_eq!(result, Ok("".into()));
        sleep(ms(2000)).await;
        let before = Instant::now();
        let _call = spawn_all(&client, &["b"]);
        assert_eq!(server.request().await.at, before);
    }

    #[tokio::test(start_paused = true)]
    async fn gap_counts_from_the_send_when_opening_is_slow() {
        let (client, mut server) = client(Game::Quake3);
        server.set_open_delay(ms(300));
        let calls = spawn_all(&client, &["a", "b"]);
        let a = server.request().await;
        server.set_open_delay(Duration::ZERO);
        a.reply(&print(""));
        let b = server.request().await;
        b.reply(&print(""));
        assert_eq!(b.at - a.at, ms(1000));
        for call in calls {
            assert_eq!(call.await.unwrap(), Ok("".into()));
        }
    }

    #[tokio::test(start_paused = true)]
    async fn slow_open_times_out() {
        let (client, mut server) = client(Game::Quake3);
        let client = client.with_timeout(ms(1000));
        server.set_open_delay(ms(2000));
        let before = Instant::now();
        assert_eq!(client.command("a").await, Err(Error::Timeout));
        assert_eq!(Instant::now() - before, ms(1000));
        assert!(server.try_request().is_none());
        server.set_open_delay(Duration::ZERO);
        let failed = Instant::now();
        let (result, b) = answered(&client, &mut server, "b", &print("")).await;
        assert_eq!(result, Ok("".into()));
        assert_eq!(b.at, failed + ms(1000));
    }

    #[tokio::test(start_paused = true)]
    async fn deadline_starts_at_the_send() {
        let (client, mut server) = client(Game::Quake3);
        let mut calls = spawn_all(&client, &["a", "b"]).into_iter();
        let a = server.request().await;
        assert_eq!(calls.next().unwrap().await.unwrap(), Err(Error::Timeout));
        assert_eq!(Instant::now() - a.at, ms(5000));
        let b = server.request().await;
        assert_eq!(b.at, a.at + ms(5000));
        assert_eq!(calls.next().unwrap().await.unwrap(), Err(Error::Timeout));
        assert_eq!(Instant::now() - b.at, ms(5000));
    }

    #[tokio::test(start_paused = true)]
    async fn with_timeout_replaces_the_deadline() {
        let (client, mut server) = client(Game::Quake3);
        let client = client.with_timeout(ms(1000));
        let mut call = spawn_all(&client, &["a"]);
        let request = server.request().await;
        assert_eq!(call.pop().unwrap().await.unwrap(), Err(Error::Timeout));
        assert_eq!(Instant::now() - request.at, ms(1000));
    }

    #[tokio::test(start_paused = true)]
    async fn longest_timeout_still_returns_the_reply() {
        let (client, mut server) = client(Game::Quake3);
        let client = client.with_timeout(Duration::MAX);
        let (result, _) = answered(&client, &mut server, "a", &print("ok\n")).await;
        assert_eq!(result, Ok("ok\n".into()));
    }

    #[tokio::test(start_paused = true)]
    async fn dropped_before_send_never_runs() {
        let (client, mut server) = client(Game::Quake3);
        let mut a = spawn_all(&client, &["a"]);
        assert_eq!(server.request().await.bytes, rcon("a"));
        assert!(timeout(ms(1000), client.command("b")).await.is_err());
        let mut c = spawn_all(&client, &["c"]);
        let request = server.request().await;
        assert_eq!(request.bytes, rcon("c"));
        request.reply(&print(""));
        assert_eq!(a.pop().unwrap().await.unwrap(), Err(Error::Timeout));
        assert_eq!(c.pop().unwrap().await.unwrap(), Ok("".into()));
        assert!(server.try_request().is_none());
    }

    #[tokio::test(start_paused = true)]
    async fn dropped_during_the_gap_never_runs() {
        let (client, mut server) = client(Game::Quake3);
        let (result, a) = answered(&client, &mut server, "a", &print("")).await;
        assert_eq!(result, Ok("".into()));
        assert!(
            timeout(ms(500) - (Instant::now() - a.at), client.command("b"))
                .await
                .is_err()
        );
        assert_eq!(Instant::now() - a.at, ms(500));
        let (result, c) = answered(&client, &mut server, "c", &print("")).await;
        assert_eq!(c.bytes, rcon("c"));
        assert_eq!(c.at - a.at, ms(1000));
        assert_eq!(result, Ok("".into()));
        assert!(server.try_request().is_none());
    }

    #[tokio::test(start_paused = true)]
    async fn dropped_on_the_wire_finishes_inside() {
        let (client, mut server) = client(Game::Quake3);
        let mut call = Box::pin(client.command("a"));
        let a = tokio::select! {
            _ = &mut call => unreachable!("the server has not answered"),
            request = server.request() => request,
        };
        drop(call);
        sleep(ms(200)).await;
        assert!(a.reply(&print("a\n")), "the exchange outlives the caller");
        let (result, b) = answered(&client, &mut server, "b", &print("b\n")).await;
        assert_eq!(b.at - a.at, ms(1000));
        assert_eq!(result, Ok("b\n".into()));
    }

    #[tokio::test(start_paused = true)]
    async fn rejected_password_latches() {
        let (client, mut server) = client(Game::Quake3);
        let (result, _) = answered(&client, &mut server, "a", &print("Bad rconpassword.\n")).await;
        assert_eq!(result, Err(Error::Auth));
        assert_eq!(client.command("b").await, Err(Error::Auth));
        assert!(server.try_request().is_none());
    }

    #[tokio::test(start_paused = true)]
    async fn queued_call_behind_a_rejection_sends_nothing() {
        let (client, mut server) = client(Game::Quake3);
        let mut calls = spawn_all(&client, &["a", "b"]).into_iter();
        server.request().await.reply(&print("Bad rconpassword.\n"));
        assert_eq!(calls.next().unwrap().await.unwrap(), Err(Error::Auth));
        assert_eq!(calls.next().unwrap().await.unwrap(), Err(Error::Auth));
        assert!(server.try_request().is_none());
    }

    #[tokio::test(start_paused = true)]
    async fn missing_server_password_does_not_latch() {
        let (client, mut server) = client(Game::Quake3);
        let no_password = print("No rconpassword set on the server.\n");
        let (result, _) = answered(&client, &mut server, "a", &no_password).await;
        assert_eq!(result, Err(Error::Auth));
        let (result, _) = answered(&client, &mut server, "b", &print("ok\n")).await;
        assert_eq!(result, Ok("ok\n".into()));
    }

    #[tokio::test(start_paused = true)]
    async fn quakeworld_refusal_does_not_latch() {
        for game in [Game::QuakeWorld, Game::QuakeWorldMvdsv] {
            let (client, mut server) = client(game);
            let refusal = b"\xff\xff\xff\xffnBad rcon_password.\n\0";
            let (result, _) = answered(&client, &mut server, "a", refusal).await;
            assert_eq!(result, Err(Error::Auth));
            assert!(!client.latched.load(Ordering::Relaxed));
            let ok = b"\xff\xff\xff\xffnok\n\0";
            let (result, _) = answered(&client, &mut server, "b", ok).await;
            assert_eq!(result, Ok("ok\n".into()));
        }
    }

    #[tokio::test(start_paused = true)]
    async fn quakeworld_call_queued_behind_a_refusal_is_sent() {
        let (client, mut server) = client(Game::QuakeWorld);
        let mut calls = spawn_all(&client, &["a", "b"]).into_iter();
        let refusal = b"\xff\xff\xff\xffnBad rcon_password.\n\0";
        server.request().await.reply(refusal);
        assert_eq!(calls.next().unwrap().await.unwrap(), Err(Error::Auth));
        server.request().await.reply(b"\xff\xff\xff\xffnb\n\0");
        assert_eq!(calls.next().unwrap().await.unwrap(), Ok("b\n".into()));
    }

    #[tokio::test(start_paused = true)]
    async fn quake2_rejected_password_latches() {
        let (client, mut server) = client(Game::Quake2);
        let (result, _) = answered(&client, &mut server, "a", &print("Bad rcon_password.\n")).await;
        assert_eq!(result, Err(Error::Auth));
        assert_eq!(client.command("b").await, Err(Error::Auth));
        assert!(server.try_request().is_none());
    }

    #[tokio::test(start_paused = true)]
    async fn empty_password_sends_nothing() {
        let (client, mut server) = client_with(Game::Quake3, "10.0.0.5", "");
        assert_eq!(client.command("a").await, Err(Error::Auth));
        assert!(server.try_request().is_none());
        assert_eq!(client.command("b").await, Err(Error::Auth));
        assert!(server.try_request().is_none());
        assert!(!client.latched.load(Ordering::Relaxed));
    }

    /// The longest command that fits the 1023-byte line `rcon secret <command>`.
    fn longest_command() -> String {
        "x".repeat(1023 - "rcon secret ".len())
    }

    #[tokio::test(start_paused = true)]
    async fn invalid_input_sends_nothing() {
        let (client, mut server) = client(Game::Quake3);
        let too_long = longest_command() + "x";
        for command in [
            "a\nb",
            "a\rb",
            "a\0b",
            "a\u{1}b",
            "a\tb",
            "a\u{7f}b",
            "a\u{85}b",
            &too_long,
            "caf\u{e9} \u{20ac}",
        ] {
            assert!(
                matches!(client.command(command).await, Err(Error::Invalid(_))),
                "{command:?}"
            );
        }
        assert!(server.try_request().is_none());
        for (address, password) in [
            ("10.0.0.5", "lan party"),
            ("10.0.0.5", "a\"b"),
            ("10.0.0.5", "\u{20ac}"),
            ("10.0.0.5", "a\0b"),
            ("10.0.0.5", "a\u{1}b"),
            ("10.0.0.5", "a%b"),
            ("10.0.0.5", "a//b"),
            ("10.0.0.5", "a/*b"),
            ("10.0.0.5", "J\u{f6}rg"),
            ("10.0.0.5:2796O", "secret"),
        ] {
            let (client, mut server) = client_with(Game::Quake3, address, password);
            assert!(
                matches!(client.command("status").await, Err(Error::Invalid(_))),
                "{address} {password:?}"
            );
            assert!(server.try_request().is_none());
        }
    }

    #[tokio::test(start_paused = true)]
    async fn percent_in_a_password_is_sent_where_the_server_keeps_it() {
        let (client, mut server) = client_with(Game::Quake2, "10.0.0.5", "50%off");
        let (result, request) = answered(&client, &mut server, "status", &print("ok\n")).await;
        assert_eq!(result, Ok("ok\n".into()));
        assert_eq!(request.bytes, b"\xff\xff\xff\xffrcon 50%off status");
    }

    #[tokio::test(start_paused = true)]
    async fn longest_command_is_sent() {
        let (client, mut server) = client(Game::Quake3);
        let command = longest_command();
        let (result, request) = answered(&client, &mut server, &command, &print("")).await;
        assert_eq!(result, Ok("".into()));
        assert_eq!(request.bytes, rcon(&command));
    }

    #[tokio::test(start_paused = true)]
    async fn clones_share_queue_and_latch() {
        let (client, mut server) = client(Game::Quake3);
        let clone = client.clone();
        let (result, _) = answered(&clone, &mut server, "a", &print("Bad rconpassword.\n")).await;
        assert_eq!(result, Err(Error::Auth));
        assert_eq!(client.command("b").await, Err(Error::Auth));
        assert!(server.try_request().is_none());
    }

    #[tokio::test(start_paused = true)]
    async fn events_never_yield() {
        let (client, _server) = client(Game::Quake3);
        let mut events = client.events();
        assert!(
            timeout(Duration::from_secs(3600), events.next())
                .await
                .is_err()
        );
    }

    #[test]
    fn debug_hides_the_password() {
        let text = format!("{:?}", Client::new(Game::Quake3, "10.0.0.5", "s3cret-pw"));
        assert!(!text.contains("s3cret-pw"));
        assert!(text.contains("10.0.0.5"));
    }

    #[test]
    fn new_works_without_a_runtime_and_the_client_works_in_one_later() {
        let client = Client::new(Game::Quake3, "10.0.0.5", "secret");
        let (net, mut server) = fake();
        let client = client.with_network(net);
        tokio::runtime::Builder::new_current_thread()
            .enable_time()
            .start_paused(true)
            .build()
            .unwrap()
            .block_on(async {
                let call = tokio::spawn(async move { client.command("status").await });
                server.request().await.reply(b"\xff\xff\xff\xffprint\nok\n");
                assert_eq!(call.await.unwrap(), Ok("ok\n".into()));
            });
    }

    const S: &[u8] = b"\xff\xff\xff\xffstatusResponse\n\\mapname\\q3dm17\n";
    const GETSTATUS: &[u8] = b"\xff\xff\xff\xffgetstatus";

    fn spawn_status(client: &Client) -> tokio::task::JoinHandle<Result<Status, Error>> {
        let client = client.clone();
        tokio::spawn(async move { client.status().await })
    }

    fn q3dm17(result: Result<Status, Error>) -> bool {
        result.is_ok_and(|status| status.map.as_deref() == Some("q3dm17"))
    }

    #[tokio::test(start_paused = true)]
    async fn status_round_trip() {
        let (client, mut server) = client(Game::Quake3);
        let call = spawn_status(&client);
        let request = server.request().await;
        request.reply(S);
        assert!(q3dm17(call.await.unwrap()));
        assert_eq!(request.bytes, GETSTATUS);
        assert!(client.status_query.lock().unwrap().is_none());
    }

    #[tokio::test(start_paused = true)]
    async fn failed_open_is_retried_one_gap_apart() {
        let (client, mut server) = client(Game::Quake3);
        let client = client.with_timeout(ms(100));
        server.set_open_delay(ms(2000));
        let before = Instant::now();
        assert_eq!(client.status().await, Err(Error::Timeout));
        // Opens time out at 100 ms and, one gap later, at 1200 ms.
        // A third would end after the deadline, 2 s from the first failure.
        assert_eq!(Instant::now() - before, ms(1200));
        assert!(server.try_request().is_none());
    }

    #[tokio::test(start_paused = true)]
    async fn silent_server_gets_two_queries() {
        let (client, mut server) = client(Game::Quake3);
        let call = spawn_status(&client);
        let a = server.request().await;
        let b = server.request().await;
        assert_eq!(
            (a.bytes.as_slice(), b.bytes.as_slice()),
            (GETSTATUS, GETSTATUS)
        );
        assert_eq!(b.at - a.at, ms(1000));
        assert_eq!(call.await.unwrap(), Err(Error::Timeout));
        assert_eq!(Instant::now() - a.at, ms(1500));
        assert!(server.try_request().is_none());
    }

    #[tokio::test(start_paused = true)]
    async fn quake2_silent_server_gets_three_queries() {
        let (client, mut server) = client(Game::Quake2);
        let call = spawn_status(&client);
        let mut sent = Vec::new();
        for _ in 0..3 {
            let request = server.request().await;
            assert_eq!(request.bytes, b"\xff\xff\xff\xffstatus");
            sent.push(request.at);
        }
        assert_eq!((sent[1] - sent[0], sent[2] - sent[0]), (ms(600), ms(1200)));
        assert_eq!(call.await.unwrap(), Err(Error::Timeout));
        assert_eq!(Instant::now() - sent[0], ms(1700));
        assert!(server.try_request().is_none());
    }

    #[tokio::test(start_paused = true)]
    async fn second_attempt_can_succeed() {
        let (client, mut server) = client(Game::Quake3);
        let call = spawn_status(&client);
        let a = server.request().await;
        server.request().await.reply(S);
        assert!(q3dm17(call.await.unwrap()));
        assert_eq!(Instant::now() - a.at, ms(1000));
    }

    #[tokio::test(start_paused = true)]
    async fn protocol_error_is_not_retried() {
        let (client, mut server) = client(Game::Quake3);
        let call = spawn_status(&client);
        server.request().await.reply(&print("x"));
        assert_eq!(call.await.unwrap(), Err(Error::Protocol));
        sleep(ms(5000)).await;
        assert!(server.try_request().is_none());
    }

    #[tokio::test(start_paused = true)]
    async fn concurrent_calls_share_one_query() {
        let (client, mut server) = client(Game::Quake3);
        let calls: Vec<_> = (0..20).map(|_| spawn_status(&client)).collect();
        server.request().await.reply(S);
        let mut results = Vec::new();
        for call in calls {
            results.push(call.await.unwrap());
        }
        assert!(q3dm17(results[0].clone()));
        assert!(results.iter().all(|result| *result == results[0]));
        assert!(server.try_request().is_none());
    }

    #[tokio::test(start_paused = true)]
    async fn a_later_call_sends_a_new_query() {
        let (client, mut server) = client(Game::Quake3);
        let call = spawn_status(&client);
        let a = server.request().await;
        a.reply(S);
        assert!(q3dm17(call.await.unwrap()));
        let call = spawn_status(&client);
        let b = server.request().await;
        b.reply(S);
        assert!(q3dm17(call.await.unwrap()));
        assert_eq!(b.at - a.at, ms(1000));
    }

    #[tokio::test(start_paused = true)]
    async fn status_and_commands_share_the_gap() {
        let (client, mut server) = client(Game::Quake3);
        let (result, command) = answered(&client, &mut server, "a", &print("")).await;
        assert_eq!(result, Ok("".into()));
        let call = spawn_status(&client);
        let request = server.request().await;
        request.reply(S);
        assert!(q3dm17(call.await.unwrap()));
        assert_eq!(request.bytes, GETSTATUS);
        assert_eq!(request.at - command.at, ms(1000));
    }

    #[tokio::test(start_paused = true)]
    async fn status_works_when_latched() {
        let (client, mut server) = client(Game::Quake3);
        let (result, _) = answered(&client, &mut server, "a", &print("Bad rconpassword.\n")).await;
        assert_eq!(result, Err(Error::Auth));
        let call = spawn_status(&client);
        server.request().await.reply(S);
        assert!(q3dm17(call.await.unwrap()));
    }

    #[tokio::test(start_paused = true)]
    async fn status_works_without_a_password() {
        let (client, mut server) = client_with(Game::Quake3, "10.0.0.5", "");
        let call = spawn_status(&client);
        server.request().await.reply(S);
        assert!(q3dm17(call.await.unwrap()));
    }

    #[tokio::test(start_paused = true)]
    async fn status_with_a_malformed_address() {
        let (client, mut server) = client_with(Game::Quake3, "a b", "secret");
        assert_eq!(
            client.status().await,
            Err(Error::Invalid("malformed address"))
        );
        assert!(server.try_request().is_none());
    }

    #[tokio::test(start_paused = true)]
    async fn dropped_first_caller_does_not_fail_the_others() {
        let (client, mut server) = client(Game::Quake3);
        let first = spawn_status(&client);
        let second = spawn_status(&client);
        let request = server.request().await;
        first.abort();
        assert!(first.await.unwrap_err().is_cancelled());
        request.reply(S);
        assert!(q3dm17(second.await.unwrap()));
    }

    #[tokio::test(start_paused = true)]
    async fn status_task_that_died_is_replaced() {
        let (client, mut server) = client(Game::Quake3);
        let (dead, result) = watch::channel(None);
        drop(dead);
        *client.status_query.lock().unwrap() = Some(result);
        let call = tokio::spawn({
            let client = client.clone();
            async move { client.status().await }
        });
        server.request().await.reply(S);
        assert!(q3dm17(call.await.unwrap()));
    }

    #[test]
    fn quote_keeps_one_argument() {
        let q3 = Client::new(Game::Quake3, "h", "p");
        assert_eq!(q3.quote("Sarge"), Ok("\"Sarge\"".into()));
        assert_eq!(q3.quote("a b; quit"), Ok("\"a b; quit\"".into()));
        assert_eq!(q3.quote(""), Ok("\"\"".into()));
        assert_eq!(q3.quote("J\u{f6}rg"), Ok("\"J\u{f6}rg\"".into()));
        for bad in [
            "a\"b", "a\nb", "a\rb", "a\0b", "a\u{1}b", "a\tb", "a\u{7f}b",
        ] {
            assert!(matches!(q3.quote(bad), Err(Error::Invalid(_))), "{bad:?}");
        }
        let q2 = Client::new(Game::Quake2, "h", "p");
        assert_eq!(q2.quote("Sarge"), Ok("Sarge".into()));
        assert_eq!(q2.quote("!~^1x"), Ok("!~^1x".into()));
        assert_eq!(q2.quote("a/b"), Ok("a/b".into()));
        for bad in [
            "",
            "//x",
            "a//b",
            "a/*b",
            "a b",
            "a\"b",
            "a;b",
            "$rcon_password",
            "a\u{1}b",
            "a\0b",
            "a\u{7f}b",
            "J\u{f6}rg",
            "a\u{a0}b",
        ] {
            assert!(matches!(q2.quote(bad), Err(Error::Invalid(_))), "{bad:?}");
        }
        // Quoting is unverified for these, so they get the strict rule.
        for game in [
            Game::EliteForce,
            Game::SoldierOfFortune2,
            Game::MedalOfHonorAlliedAssault,
        ] {
            let client = Client::new(game, "h", "p");
            assert_eq!(client.quote("Sarge"), Ok("Sarge".into()), "{game:?}");
            assert!(
                matches!(client.quote("a b"), Err(Error::Invalid(_))),
                "{game:?}"
            );
        }
    }
}

#[cfg(all(test, feature = "goldsrc"))]
mod goldsrc_tests {
    use super::*;
    use crate::a2s;
    use crate::a2s::fixtures::{CH, assert_lan_party, info, players};
    use crate::goldsrc::fixtures::{BAN_NOTICE, C, print};
    use crate::goldsrc::packet::CHALLENGE_REQUEST;
    use crate::net::fake::{FakeServer, Request, fake};
    use tokio::time::sleep;

    /// The datagram the client sends for `command` with the password `secret` and challenge 42.
    fn rcon(command: &str) -> Vec<u8> {
        [b"\xff\xff\xff\xffrcon 42 \"secret\" ", command.as_bytes()].concat()
    }

    fn ms(n: u64) -> Duration {
        Duration::from_millis(n)
    }

    fn client_with(address: &str, password: &str) -> (Client, FakeServer) {
        let (net, server) = fake();
        let client = Client::new(Game::CounterStrike16, address, password).with_network(net);
        (client, server)
    }

    fn client() -> (Client, FakeServer) {
        client_with("10.0.0.5", "secret")
    }

    /// Answers the next challenge request with `C` and the rcon request with `reply`.
    /// Returns both requests.
    async fn serve(server: &mut FakeServer, reply: &[u8]) -> (Request, Request) {
        let challenge = server.request().await;
        assert_eq!(challenge.bytes, CHALLENGE_REQUEST);
        challenge.reply(C);
        let rcon = server.request().await;
        rcon.reply(reply);
        (challenge, rcon)
    }

    /// Runs `command` and answers it with `reply`.
    async fn answered(
        client: &Client,
        server: &mut FakeServer,
        command: &str,
        reply: &[u8],
    ) -> (Result<String, Error>, Request, Request) {
        let (result, (challenge, rcon)) =
            tokio::join!(client.command(command), serve(server, reply));
        (result, challenge, rcon)
    }

    #[tokio::test(start_paused = true)]
    async fn goldsrc_command_round_trip() {
        let (client, mut server) = client();
        let (result, _, sent) = answered(&client, &mut server, "status", &print("ok\n")).await;
        assert_eq!(result, Ok("ok\n".into()));
        assert_eq!(sent.bytes, rcon("status"));
        assert!(server.try_request().is_none());
    }

    #[tokio::test(start_paused = true)]
    async fn goldsrc_default_port_is_27015() {
        let (client, mut server) = client();
        let (_, challenge, _) = answered(&client, &mut server, "status", &print("")).await;
        assert_eq!(
            (challenge.host.as_str(), challenge.port),
            ("10.0.0.5", 27015)
        );
    }

    #[tokio::test(start_paused = true)]
    async fn goldsrc_bad_password_latches() {
        let (client, mut server) = client();
        let bad = print("Bad rcon_password.\n");
        let (result, _, _) = answered(&client, &mut server, "a", &bad).await;
        assert_eq!(result, Err(Error::Auth));
        assert_eq!(client.command("b").await, Err(Error::Auth));
        assert!(server.try_request().is_none());
    }

    #[tokio::test(start_paused = true)]
    async fn goldsrc_bad_password_near_the_deadline_latches() {
        let (client, mut server) = client();
        let client = client.with_timeout(ms(100));
        let (result, ()) = tokio::join!(client.command("a"), async {
            let challenge = server.request().await;
            challenge.reply(C);
            let rcon = server.request().await;
            sleep(ms(50)).await;
            rcon.reply(&print("Bad rcon_password.\n"));
        });
        assert_eq!(result, Err(Error::Auth));
        assert_eq!(client.command("b").await, Err(Error::Auth));
        assert!(server.try_request().is_none());
    }

    #[tokio::test(start_paused = true)]
    async fn goldsrc_refusals_do_not_latch() {
        let (client, mut server) = client();
        for text in [
            "Bad rcon_password.\nNo password set for this server.\n",
            "Bad rcon_password.\nNo privilege.\n",
            "You have been banned from this server.\n",
        ] {
            let (result, _, _) = answered(&client, &mut server, "a", &print(text)).await;
            assert_eq!(result, Err(Error::Auth), "{text:?}");
            let (result, _, _) = answered(&client, &mut server, "b", &print("ok\n")).await;
            assert_eq!(result, Ok("ok\n".into()), "{text:?}");
        }
    }

    #[tokio::test(start_paused = true)]
    async fn goldsrc_ban_at_the_challenge_does_not_latch() {
        let (client, mut server) = client();
        let (result, ()) = tokio::join!(client.command("a"), async {
            let challenge = server.request().await;
            assert_eq!(challenge.bytes, CHALLENGE_REQUEST);
            challenge.reply(BAN_NOTICE);
        });
        assert_eq!(result, Err(Error::Auth));
        assert!(server.try_request().is_none());
        let (result, _, _) = answered(&client, &mut server, "b", &print("ok\n")).await;
        assert_eq!(result, Ok("ok\n".into()));
    }

    #[tokio::test(start_paused = true)]
    async fn goldsrc_exchanges_are_1500_ms_apart() {
        let (client, mut server) = client();
        let calls: Vec<_> = ["a", "b"]
            .into_iter()
            .map(|command| {
                let client = client.clone();
                tokio::spawn(async move { client.command(command).await })
            })
            .collect();
        let (a, _) = serve(&mut server, &print("")).await;
        let (b, _) = serve(&mut server, &print("")).await;
        assert_eq!(b.at - a.at, ms(1500));
        for call in calls {
            assert_eq!(call.await.unwrap(), Ok("".into()));
        }
    }

    #[tokio::test(start_paused = true)]
    async fn goldsrc_invalid_input_sends_nothing() {
        // The longest command for `secret` fills the 514-byte datagram with a 10-digit challenge.
        let too_long = "x".repeat(514 - b"\xff\xff\xff\xffrcon 4294967295 \"secret\" ".len() + 1);
        for (password, command) in [
            ("a\"b", "status"),
            ("secret", "a\nb"),
            ("secret", &too_long),
        ] {
            let (client, mut server) = client_with("10.0.0.5", password);
            assert!(
                matches!(client.command(command).await, Err(Error::Invalid(_))),
                "{password:?} {command:?}"
            );
            assert!(server.try_request().is_none());
        }
    }

    #[tokio::test(start_paused = true)]
    async fn goldsrc_empty_password_sends_nothing() {
        let (client, mut server) = client_with("10.0.0.5", "");
        assert_eq!(client.command("a").await, Err(Error::Auth));
        assert!(server.try_request().is_none());
        assert!(!client.latched.load(Ordering::Relaxed));
    }

    fn spawn_status(client: &Client) -> tokio::task::JoinHandle<Result<Status, Error>> {
        let client = client.clone();
        tokio::spawn(async move { client.status().await })
    }

    /// Answers the info and players requests of one status query.
    async fn serve_status(server: &mut FakeServer) {
        let request = server.request().await;
        assert_eq!(request.bytes, a2s::info_request(None));
        request.reply(&info());
        let request = server.request().await;
        assert_eq!(request.bytes, a2s::players_request(None));
        request.reply(&players());
    }

    #[tokio::test(start_paused = true)]
    async fn goldsrc_status_round_trip() {
        let (client, mut server) = client();
        let call = spawn_status(&client);
        serve_status(&mut server).await;
        assert_lan_party(call.await.unwrap().unwrap());
    }

    #[tokio::test(start_paused = true)]
    async fn goldsrc_status_works_when_latched() {
        let (client, mut server) = client();
        let bad = print("Bad rcon_password.\n");
        let (result, _, _) = answered(&client, &mut server, "a", &bad).await;
        assert_eq!(result, Err(Error::Auth));
        let call = spawn_status(&client);
        serve_status(&mut server).await;
        assert_lan_party(call.await.unwrap().unwrap());
    }

    #[tokio::test(start_paused = true)]
    async fn goldsrc_silent_server_gets_one_status_query() {
        let (client, mut server) = client();
        let call = spawn_status(&client);
        let a = server.request().await;
        assert_eq!(a.bytes, a2s::info_request(None));
        assert_eq!(call.await.unwrap(), Err(Error::Timeout));
        assert_eq!(Instant::now() - a.at, ms(2000));
        assert!(server.try_request().is_none());
    }

    #[tokio::test(start_paused = true)]
    async fn goldsrc_status_survives_four_slow_round_trips() {
        let (client, mut server) = client();
        let call = spawn_status(&client);
        let replies = [CH, &info(), CH, &players()];
        for reply in replies {
            let request = server.request().await;
            sleep_until(request.at + ms(450)).await;
            request.reply(reply);
        }
        assert_lan_party(call.await.unwrap().unwrap());
    }

    #[tokio::test(start_paused = true)]
    async fn goldsrc_banned_status_is_auth_and_not_retried() {
        let (client, mut server) = client();
        let call = spawn_status(&client);
        server.request().await.reply(BAN_NOTICE);
        assert_eq!(call.await.unwrap(), Err(Error::Auth));
        sleep(ms(5000)).await;
        assert!(server.try_request().is_none());
    }

    #[test]
    fn goldsrc_quote() {
        let client = Client::new(Game::CounterStrike16, "h", "p");
        assert_eq!(client.quote("a b"), Ok("\"a b\"".into()));
    }
}

#[cfg(all(test, feature = "source"))]
mod source_tests {
    use super::*;
    use crate::a2s;
    use crate::a2s::fixtures::{assert_lan_party, info, players};
    use crate::net::fake::{Connection, FakeServer, fake};
    use crate::source::fixtures::{packet, packet_at, serve_auth};
    use crate::source::packet::{AUTH, AUTH_RESPONSE, COMMAND, MARKER_TAIL, RESPONSE, encode};
    use tokio::task::JoinHandle;
    use tokio::time::sleep;

    fn ms(n: u64) -> Duration {
        Duration::from_millis(n)
    }

    fn client_with(password: &str) -> (Client, FakeServer) {
        let (net, server) = fake();
        let client = Client::new(Game::CounterStrikeSource, "10.0.0.5", password).with_network(net);
        (client, server)
    }

    fn client() -> (Client, FakeServer) {
        client_with("secret")
    }

    /// Reads one command packet and answers it with `text` the Source 1 way:
    /// the reply, then the mirror of the marker and `MARKER_TAIL`.
    /// Returns the command and when the client sent it.
    async fn serve(connection: &mut Connection, text: &str) -> (String, Instant) {
        let (command, at) = packet_at(connection).await;
        assert_eq!(command.kind, COMMAND, "a command, not the password");
        connection.send(&encode(command.id, RESPONSE, text.as_bytes()));
        let marker = packet(connection).await;
        assert_eq!((marker.kind, marker.body.as_slice()), (RESPONSE, &b""[..]));
        connection.send(&encode(marker.id, RESPONSE, b""));
        connection.send(&encode(marker.id, RESPONSE, MARKER_TAIL));
        (String::from_utf8(command.body).unwrap(), at)
    }

    /// Runs `command` on a new connection, accepts the password and answers with `text`.
    /// Returns the result and the server end of the connection.
    /// The client sends the password as it connects, so `Connection::at` is its time.
    async fn answered(
        client: &Client,
        server: &mut FakeServer,
        command: &str,
        text: &str,
    ) -> (Result<String, Error>, Connection) {
        tokio::join!(client.command(command), async {
            let mut connection = server.connection().await;
            serve_auth(&mut connection).await;
            assert_eq!(serve(&mut connection, text).await.0, command);
            connection
        })
    }

    /// Runs `command` on the kept `connection` and answers with `text`.
    async fn answered_on(
        client: &Client,
        connection: &mut Connection,
        command: &str,
        text: &str,
    ) -> Result<String, Error> {
        let (result, (sent, _)) = tokio::join!(client.command(command), serve(connection, text));
        assert_eq!(sent, command);
        result
    }

    /// Reads the auth packet and rejects the password the Source 1 way:
    /// an empty response value, then the auth response with id -1.
    async fn reject_password(connection: &mut Connection) {
        let auth = packet(connection).await;
        assert_eq!(auth.kind, AUTH);
        connection.send(&encode(auth.id, RESPONSE, b""));
        connection.send(&encode(-1, AUTH_RESPONSE, b""));
    }

    /// Spawns one `command` call per entry, in order, each on its own clone.
    fn spawn_all(
        client: &Client,
        commands: &[&'static str],
    ) -> Vec<JoinHandle<Result<String, Error>>> {
        commands
            .iter()
            .map(|&command| {
                let client = client.clone();
                tokio::spawn(async move { client.command(command).await })
            })
            .collect()
    }

    #[tokio::test(start_paused = true)]
    async fn source_command_round_trip() {
        let (client, mut server) = client();
        let (result, mut connection) =
            answered(&client, &mut server, "status", "hostname: x\n").await;
        assert_eq!(result, Ok("hostname: x\n".into()));
        assert!(connection.try_received().is_none());
    }

    #[tokio::test(start_paused = true)]
    async fn source_default_port_is_27015() {
        let (client, mut server) = client();
        let (_, connection) = answered(&client, &mut server, "status", "").await;
        assert_eq!(
            (connection.host.as_str(), connection.port),
            ("10.0.0.5", 27015)
        );
    }

    #[tokio::test(start_paused = true)]
    async fn source_commands_share_one_connection() {
        let (client, mut server) = client();
        let (result, mut connection) = answered(&client, &mut server, "a", "a\n").await;
        assert_eq!(result, Ok("a\n".into()));
        // `serve` checks that the next packet is the command, not a second password.
        let result = answered_on(&client, &mut connection, "b", "b\n").await;
        assert_eq!(result, Ok("b\n".into()));
        assert!(server.try_connection().is_none());
        assert!(connection.try_received().is_none());
    }

    #[tokio::test(start_paused = true)]
    async fn source_clones_share_the_connection() {
        let (client, mut server) = client();
        let clone = client.clone();
        let (result, mut connection) = answered(&client, &mut server, "a", "a\n").await;
        assert_eq!(result, Ok("a\n".into()));
        let result = answered_on(&clone, &mut connection, "b", "b\n").await;
        assert_eq!(result, Ok("b\n".into()));
        assert!(server.try_connection().is_none());
    }

    #[tokio::test(start_paused = true)]
    async fn source_commands_are_100_ms_apart() {
        let (client, mut server) = client();
        let calls = spawn_all(&client, &["a", "b"]);
        let mut connection = server.connection().await;
        let (auth, auth_at) = packet_at(&mut connection).await;
        assert_eq!(auth.kind, AUTH);
        connection.send(&encode(auth.id, RESPONSE, b""));
        connection.send(&encode(auth.id, AUTH_RESPONSE, b""));
        let (_, a_at) = serve(&mut connection, "").await;
        let (_, b_at) = serve(&mut connection, "").await;
        assert_eq!(a_at, auth_at);
        assert_eq!(b_at - auth_at, ms(100));
        for call in calls {
            assert_eq!(call.await.unwrap(), Ok("".into()));
        }
    }

    #[tokio::test(start_paused = true)]
    async fn source_reconnects_after_the_server_closed() {
        let (client, mut server) = client();
        let (result, connection) = answered(&client, &mut server, "a", "a\n").await;
        assert_eq!(result, Ok("a\n".into()));
        connection.close();
        // `answered` checks the password on the new connection.
        let (result, mut connection) = answered(&client, &mut server, "b", "b\n").await;
        assert_eq!(result, Ok("b\n".into()));
        assert!(connection.try_received().is_none(), "the command came once");
        assert!(server.try_connection().is_none());
    }

    #[tokio::test(start_paused = true)]
    async fn source_changelevel_then_next_command() {
        let (client, mut server) = client();
        let (result, ()) = tokio::join!(client.command("changelevel de_dust2"), async {
            let mut connection = server.connection().await;
            serve_auth(&mut connection).await;
            let command = packet(&mut connection).await;
            assert_eq!(command.body, b"changelevel de_dust2");
            connection.send(&encode(command.id, RESPONSE, b""));
            connection.close();
        });
        assert_eq!(result, Ok("".into()));
        let (result, _) = answered(&client, &mut server, "status", "hostname: x\n").await;
        assert_eq!(result, Ok("hostname: x\n".into()));
    }

    #[tokio::test(start_paused = true)]
    async fn source_timeout_drops_the_connection() {
        let (client, mut server) = client();
        let (result, (connection, command, sent)) = tokio::join!(client.command("a"), async {
            let mut connection = server.connection().await;
            serve_auth(&mut connection).await;
            let (command, sent) = packet_at(&mut connection).await;
            (connection, command, sent)
        });
        assert_eq!(result, Err(Error::Timeout));
        assert_eq!(Instant::now() - sent, ms(5000));
        assert!(connection.is_closed(), "the client closed it");
        assert!(!connection.send(&encode(command.id, RESPONSE, b"late")));
        let (result, _) = answered(&client, &mut server, "b", "b\n").await;
        assert_eq!(result, Ok("b\n".into()));
    }

    #[tokio::test(start_paused = true)]
    async fn source_timeout_on_a_kept_connection_drops_it() {
        let (client, mut server) = client();
        let (result, mut connection) = answered(&client, &mut server, "a", "a\n").await;
        assert_eq!(result, Ok("a\n".into()));
        // The second command goes out on the kept connection and gets no answer.
        let (result, (command, sent)) =
            tokio::join!(client.command("b"), packet_at(&mut connection));
        assert_eq!(command.kind, COMMAND, "a command, not the password");
        assert_eq!(result, Err(Error::Timeout));
        assert_eq!(Instant::now() - sent, ms(5000));
        // `answered` checks that the third command sends the password on a new connection.
        let (result, _) = answered(&client, &mut server, "c", "c\n").await;
        assert_eq!(result, Ok("c\n".into()));
    }

    #[tokio::test(start_paused = true)]
    async fn source_bad_password_latches() {
        let (client, mut server) = client();
        let (result, mut connection) = tokio::join!(client.command("a"), async {
            let mut connection = server.connection().await;
            reject_password(&mut connection).await;
            connection
        });
        assert_eq!(result, Err(Error::Auth));
        assert_eq!(client.command("b").await, Err(Error::Auth));
        assert!(server.try_connection().is_none());
        assert!(connection.try_received().is_none());
    }

    #[tokio::test(start_paused = true)]
    async fn source_closed_after_the_password_does_not_latch() {
        let (client, mut server) = client();
        let (result, ()) = tokio::join!(client.command("a"), async {
            let mut connection = server.connection().await;
            assert_eq!(packet(&mut connection).await.kind, AUTH);
            connection.close();
        });
        assert_eq!(result, Err(Error::Auth));
        // `answered` checks that the new connection carries the password again.
        let (result, _) = answered(&client, &mut server, "b", "b\n").await;
        assert_eq!(result, Ok("b\n".into()));
    }

    #[tokio::test(start_paused = true)]
    async fn source_queued_command_behind_a_rejection_sends_nothing() {
        let (client, mut server) = client();
        let mut calls = spawn_all(&client, &["a", "b"]).into_iter();
        let mut connection = server.connection().await;
        reject_password(&mut connection).await;
        assert_eq!(calls.next().unwrap().await.unwrap(), Err(Error::Auth));
        assert_eq!(calls.next().unwrap().await.unwrap(), Err(Error::Auth));
        assert!(server.try_connection().is_none());
        assert!(connection.try_received().is_none());
    }

    #[tokio::test(start_paused = true)]
    async fn source_refused_connection_is_a_timeout_and_does_not_latch() {
        let (client, mut server) = client();
        server.refuse_connections();
        assert_eq!(client.command("a").await, Err(Error::Timeout));
        assert!(server.try_connection().is_none());
        assert!(!client.latched.load(Ordering::Relaxed));
    }

    #[tokio::test(start_paused = true)]
    async fn source_slow_connect_times_out() {
        let (client, mut server) = client();
        let client = client.with_timeout(ms(1000));
        server.set_open_delay(ms(2000));
        let before = Instant::now();
        assert_eq!(client.command("a").await, Err(Error::Timeout));
        assert_eq!(Instant::now() - before, ms(1000));
        assert!(server.try_connection().is_none(), "nothing sent");
    }

    #[tokio::test(start_paused = true)]
    async fn source_invalid_input_opens_no_connection() {
        let (client, mut server) = client();
        for command in ["", &"x".repeat(511), "a\nb"] {
            assert!(
                matches!(client.command(command).await, Err(Error::Invalid(_))),
                "{command:?}"
            );
        }
        assert!(server.try_connection().is_none());
    }

    #[tokio::test(start_paused = true)]
    async fn source_empty_password_opens_no_connection() {
        let (client, mut server) = client_with("");
        assert_eq!(client.command("a").await, Err(Error::Auth));
        assert!(server.try_connection().is_none());
        assert!(!client.latched.load(Ordering::Relaxed));
    }

    #[tokio::test(start_paused = true)]
    async fn source_dropped_call_finishes_and_keeps_the_connection() {
        let (client, mut server) = client();
        let mut call = Box::pin(client.command("a"));
        let (mut connection, command) = tokio::select! {
            _ = &mut call => unreachable!("the server has not answered"),
            sent = async {
                let mut connection = server.connection().await;
                serve_auth(&mut connection).await;
                let command = packet(&mut connection).await;
                (connection, command)
            } => sent,
        };
        drop(call);
        assert!(connection.send(&encode(command.id, RESPONSE, b"a\n")));
        let marker = packet(&mut connection).await;
        connection.send(&encode(marker.id, RESPONSE, b""));
        connection.send(&encode(marker.id, RESPONSE, MARKER_TAIL));
        let result = answered_on(&client, &mut connection, "b", "b\n").await;
        assert_eq!(result, Ok("b\n".into()));
        assert!(server.try_connection().is_none());
    }

    fn spawn_status(client: &Client) -> JoinHandle<Result<Status, Error>> {
        let client = client.clone();
        tokio::spawn(async move { client.status().await })
    }

    /// Answers the info and players requests of one status query.
    /// Returns when the client sent the info request.
    async fn serve_status(server: &mut FakeServer) -> Instant {
        let request = server.request().await;
        assert_eq!(request.bytes, a2s::info_request(None));
        request.reply(&info());
        let sent = request.at;
        let request = server.request().await;
        assert_eq!(request.bytes, a2s::players_request(None));
        request.reply(&players());
        sent
    }

    #[tokio::test(start_paused = true)]
    async fn source_status_round_trip() {
        let (client, mut server) = client();
        let (result, mut connection) = answered(&client, &mut server, "a", "a\n").await;
        assert_eq!(result, Ok("a\n".into()));
        let call = spawn_status(&client);
        serve_status(&mut server).await;
        assert_lan_party(call.await.unwrap().unwrap());
        assert!(!connection.is_closed(), "the kept connection stays open");
        let result = answered_on(&client, &mut connection, "b", "b\n").await;
        assert_eq!(result, Ok("b\n".into()));
        assert!(server.try_connection().is_none());
    }

    #[tokio::test(start_paused = true)]
    async fn source_status_works_when_latched() {
        let (client, mut server) = client();
        let (result, _connection) = tokio::join!(client.command("a"), async {
            let mut connection = server.connection().await;
            reject_password(&mut connection).await;
            connection
        });
        assert_eq!(result, Err(Error::Auth));
        let call = spawn_status(&client);
        serve_status(&mut server).await;
        assert_lan_party(call.await.unwrap().unwrap());
    }

    #[tokio::test(start_paused = true)]
    async fn source_status_waits_1500_ms_after_a_command() {
        let (client, mut server) = client();
        let (result, connection) = answered(&client, &mut server, "a", "").await;
        assert_eq!(result, Ok("".into()));
        let call = spawn_status(&client);
        let sent = serve_status(&mut server).await;
        assert_lan_party(call.await.unwrap().unwrap());
        assert_eq!(sent - connection.at, ms(1500));
    }

    #[tokio::test(start_paused = true)]
    async fn source_command_waits_100_ms_after_a_status() {
        let (client, mut server) = client();
        let call = spawn_status(&client);
        let sent = serve_status(&mut server).await;
        assert_lan_party(call.await.unwrap().unwrap());
        let (result, connection) = answered(&client, &mut server, "a", "").await;
        assert_eq!(result, Ok("".into()));
        assert_eq!(connection.at - sent, ms(100));
    }

    #[tokio::test(start_paused = true)]
    async fn source_silent_server_gets_one_status_query() {
        let (client, mut server) = client();
        let call = spawn_status(&client);
        let a = server.request().await;
        assert_eq!(a.bytes, a2s::info_request(None));
        assert_eq!(call.await.unwrap(), Err(Error::Timeout));
        assert_eq!(Instant::now() - a.at, ms(2000));
        assert!(server.try_request().is_none());
    }

    #[tokio::test(start_paused = true)]
    async fn source_banned_status_is_auth_and_not_retried() {
        let (client, mut server) = client();
        let call = spawn_status(&client);
        server
            .request()
            .await
            .reply(b"\xff\xff\xff\xfflBanned by server\n\0");
        assert_eq!(call.await.unwrap(), Err(Error::Auth));
        sleep(ms(5000)).await;
        assert!(server.try_request().is_none());
    }

    #[test]
    fn source_quote() {
        let client = Client::new(Game::CounterStrikeSource, "h", "p");
        assert_eq!(client.quote("a b"), Ok("\"a b\"".into()));
        assert!(matches!(client.quote("a\"b"), Err(Error::Invalid(_))));
    }
}
