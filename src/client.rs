/*
 * Copyright 2026 Ronny Trommer <ronny@no42.org>
 * SPDX-License-Identifier: MIT
 */

//! The public client: ordering, pacing, deadlines and the password latch.

use crate::net::{Network, Socket};
use crate::protocol::{Protocol, Reply};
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
/// Status attempts stop once the next one could not end this long after the first send.
const STATUS_DEADLINE: Duration = Duration::from_secs(2);

/// A handle to one game server. Cheap to clone. Keep one per server and clone it.
///
/// All calls on a client and its clones run one at a time, in call order,
/// with the game's minimum gap between two sends to the server.
#[derive(Clone)]
pub struct Client {
    server: Arc<Server>,
    timeout: Duration,
    network: Network,
    /// Calls take turns through this lock, in call order.
    /// It holds the time of the last send or failed socket open.
    turn: Arc<Mutex<Option<Instant>>>,
    /// Set once the server rejects the password. Then no command is sent again.
    /// Set while holding the turn and read again once a turn comes, so the lock orders it.
    latched: Arc<AtomicBool>,
    /// The running status query, or `None` when none runs.
    status_query: Arc<std::sync::Mutex<Option<PendingStatus>>>,
}

/// Where a status query's result appears. Holds `None` until the query ends.
type PendingStatus = watch::Receiver<Option<Result<Status, Error>>>;

/// What `Client::new` was given.
struct Server {
    game: Game,
    /// As given, for `Debug`.
    address: String,
    /// `None` if `address` is malformed.
    target: Option<(String, u16)>,
    password: String,
}

impl Client {
    /// Does no network I/O and never fails. Works without a Tokio runtime.
    /// `address` is an IP address or host name, with an optional port.
    /// Without a port the game's default port is used.
    /// A malformed address or password is reported by the first call that needs it.
    /// A Quake-family password must be printable ASCII without a space, `"`, `//` or `/*`.
    /// Games on the Quake 3 engine also refuse `%`.
    /// A GoldSrc password may hold any character but `"`, a line break or a NUL.
    pub fn new(game: Game, address: &str, password: &str) -> Client {
        Client {
            server: Arc::new(Server {
                game,
                address: address.to_string(),
                target: parse_address(address, game.profile().default_port),
                password: password.to_string(),
            }),
            timeout: DEFAULT_TIMEOUT,
            network: Network::Udp,
            turn: Arc::default(),
            latched: Arc::default(),
            status_query: Arc::default(),
        }
    }

    /// Replaces the timeout of 5 seconds for this handle and its later clones.
    /// For commands it is the reply deadline, counted from the send.
    /// For commands and status it also bounds opening the socket, which resolves the host name.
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
    /// The protocol does not mark the end of a reply, so the output ends after 100 ms
    /// without a datagram. Output that pauses longer is cut, and the call still returns `Ok`.
    /// The command is sent at most once and never retried.
    /// `Error::Timeout` means no complete reply was seen. The command may still have run.
    /// A reply whose last datagram arrives within 100 ms of the timeout is a `Timeout` too.
    /// `Error::Auth` means the server rejected the password, has none set, or the
    /// password is empty. `command` also returns `Error::Auth` when the server
    /// has banned the address, or when the address lacks the privilege to use RCON (GoldSrc).
    /// A rejected password latches the client and its clones:
    /// every later command returns `Error::Auth` without sending anything.
    /// The latch never clears. Make a new `Client` after the password is fixed.
    /// A GoldSrc server bans an address for good after five wrong passwords.
    /// ReHLDS counts them per address and port, and gcon uses a new local port for
    /// each exchange, so on ReHLDS gcon alone does not reach that limit.
    /// Valve's closed build is unchecked and a NAT may keep one port, so the latch
    /// still makes gcon send a rejected password only once.
    /// A ban, a missing privilege, a missing server password or a stale challenge
    /// (GoldSrc `Bad challenge.`) does not latch.
    /// The next command asks the server again.
    /// Output that looks like the server's rejection line also latches,
    /// because the protocol cannot tell the two apart.
    /// For the Quake family that is a reply whose whole text is the line.
    /// For GoldSrc it is a reply whose first datagram starts with the line
    /// `Bad rcon_password.`. Such a rejection counts even if the reply then
    /// times out or holds a broken datagram.
    /// `Error::Protocol` means the server sent something unexpected, such as the
    /// GoldSrc reject packet for a stale challenge. Nothing ran and nothing latches.
    /// `Error::Invalid` means nothing was sent.
    /// Put every player name through [`Client::quote`] before it goes into `command`.
    ///
    /// Dropping the future before the command is sent leaves the queue and sends nothing.
    /// Once sent, the exchange runs to its end even if the future is dropped.
    pub async fn command(&self, command: &str) -> Result<String, Error> {
        let (host, port) = self.target()?;
        let protocol = self.protocol();
        let request = protocol.request(&self.server.password, command)?;
        self.check_latch()?;

        let deadline = self.timeout;
        let latched = self.latched.clone();
        let exchange = move |socket| async move {
            let reply = protocol.command(socket, request, deadline).await?;
            match reply {
                Reply::Text(text) => Ok(text),
                Reply::BadPassword => {
                    latched.store(true, Ordering::Relaxed);
                    Err(Error::Auth)
                }
                Reply::Refused => Err(Error::Auth),
            }
        };
        // A call queued behind a rejected one finds the latch set once its turn comes.
        self.send_in_turn(host, port, || self.check_latch(), exchange)
            .await?
            .result
    }

    /// Server name, map, player limit and players, from the game's public query.
    ///
    /// Needs no password, and works after a rejected password latched the client.
    /// Calls made on this client and its clones while a query runs get that query's
    /// result. They send nothing of their own.
    /// Each query attempt takes a turn with the commands and keeps the game's pacing.
    /// A silent server is asked again while the next attempt can end within 2 seconds
    /// of the first send. A Quake-family attempt waits 500 ms for the reply.
    /// A GoldSrc query needs up to four round trips, so it gets the whole 2 seconds
    /// and one attempt.
    /// So a call ends within 2 seconds of the first send, plus the time to open each
    /// socket, which the client's timeout bounds. Commands that queue between two
    /// attempts delay the later attempt further.
    /// `Error::Timeout` means no attempt got a reply.
    /// `Error::Auth` means a GoldSrc server answered with text, such as its ban notice.
    /// It is not asked again.
    ///
    /// GoldSrc servers report no ping and no variables.
    ///
    /// The query finishes even if every caller is dropped.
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

    /// Sends status attempts until one gets a reply or the next could not end in time.
    /// Only `Timeout` is retried.
    async fn query_status(&self) -> Result<Status, Error> {
        let (host, port) = self.target()?;
        let protocol = self.protocol();
        let pacing = self.server.game.profile().pacing;
        let wait = protocol.status_wait();
        let mut first_send = None;
        loop {
            let exchange = |socket| protocol.status(socket, wait);
            let Sent { at, result } = self.send_in_turn(host, port, || Ok(()), exchange).await?;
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
    pub fn quote(&self, value: &str) -> Result<String, Error> {
        self.protocol().quote(value)
    }

    /// Lines the server pushes on its own. Quake-family and GoldSrc servers push nothing,
    /// so `next` never returns.
    pub fn events(&self) -> Events {
        Events { _private: () }
    }

    fn protocol(&self) -> Protocol {
        self.server.game.profile().protocol
    }

    /// The host and port to send to, or `Invalid` for a malformed address.
    fn target(&self) -> Result<(&str, u16), Error> {
        match &self.server.target {
            Some((host, port)) => Ok((host, *port)),
            None => Err(Error::Invalid("malformed address")),
        }
    }

    fn check_latch(&self) -> Result<(), Error> {
        if self.latched.load(Ordering::Relaxed) {
            Err(Error::Auth)
        } else {
            Ok(())
        }
    }

    /// Runs `exchange` on a socket to `host:port` as this client's next send.
    ///
    /// Waits for the turn, which comes after all earlier calls on this client and its clones.
    /// Then calls `admit`, whose error ends the call with nothing sent.
    /// Then waits until the game's pacing has passed since the previous send.
    /// Then opens the socket, which resolves the host name. An open that takes longer
    /// than the client's timeout is `Error::Timeout`.
    /// A failed open counts as a send for pacing, so the next call waits one gap after it.
    /// Dropping the returned future up to here sends nothing.
    /// `exchange` then runs in a task of its own that keeps the turn until it ends,
    /// so it finishes even if the returned future is dropped.
    ///
    /// The outer error is the one from `admit`. Otherwise returns the time of the send,
    /// or of the failed open, with the result of the open and the exchange.
    async fn send_in_turn<T, F>(
        &self,
        host: &str,
        port: u16,
        admit: impl FnOnce() -> Result<(), Error>,
        exchange: impl FnOnce(Socket) -> F,
    ) -> Result<Sent<T>, Error>
    where
        T: Send + 'static,
        F: Future<Output = Result<T, Error>> + Send + 'static,
    {
        let mut turn = self.turn.clone().lock_owned().await;
        admit()?;
        if let Some(last_send) = *turn {
            sleep_until(last_send + self.server.game.profile().pacing).await;
        }
        let opened = timeout(self.timeout, self.network.open(host, port))
            .await
            .unwrap_or(Err(Error::Timeout));
        // The exchange sends at once on an open socket, so this is the time of the send.
        // A failed open is stamped too, so retries of an unresolvable host keep the gap.
        let sent_at = Instant::now();
        *turn = Some(sent_at);
        let socket = match opened {
            Ok(socket) => socket,
            Err(err) => {
                return Ok(Sent {
                    at: sent_at,
                    result: Err(err),
                });
            }
        };
        let exchange = exchange(socket);
        let task = tokio::spawn(async move {
            let result = exchange.await;
            drop(turn);
            result
        });
        // A panic in the exchange is a bug in reply handling, not the caller's.
        Ok(Sent {
            at: sent_at,
            result: task.await.unwrap_or(Err(Error::Protocol)),
        })
    }
}

/// What `send_in_turn` returns once an exchange ran.
struct Sent<T> {
    /// The time of the send, or of the failed open.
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
/// `None` for an empty host, a host with whitespace, or a port outside 1 to 65535.
fn parse_address(address: &str, default_port: u16) -> Option<(String, u16)> {
    if address.parse::<Ipv6Addr>().is_ok() {
        return Some((address.to_string(), default_port));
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
        None => default_port,
        // `u16::from_str` accepts a leading `+`, so check the digits first.
        Some(port) if !port.bytes().all(|b| b.is_ascii_digit()) => return None,
        Some(port) => port.parse().ok().filter(|&port| port != 0)?,
    };
    Some((host.to_string(), port))
}

/// Lines a server pushes on its own, from [`Client::events`].
pub struct Events {
    _private: (),
}

impl Events {
    /// The next pushed line.
    /// `None` once no line can ever arrive again.
    /// Quake-family and GoldSrc servers push nothing, so for them this never returns at all.
    pub async fn next(&mut self) -> Option<Event> {
        std::future::pending().await
    }
}

/// Something a server pushed on its own.
#[derive(Debug, Clone, PartialEq, Eq)]
#[non_exhaustive]
pub enum Event {
    /// One line of console output.
    Line(String),
}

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
        let p = |a| parse_address(a, 27960);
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
    use crate::goldsrc::packet::CHALLENGE_REQUEST;
    use crate::net::fake::{FakeServer, Request, fake};
    use tokio::time::sleep;

    /// The challenge reply for 42.
    const C: &[u8] = b"\xff\xff\xff\xffchallenge rcon 42\n\0";
    const BANNED: &[u8] = b"\xff\xff\xff\xfflYou have been banned from this server.\n\0";
    const H: &[u8] = b"\xff\xff\xff\xff";

    fn print(text: &str) -> Vec<u8> {
        [b"\xff\xff\xff\xffl", text.as_bytes(), b"\0\0"].concat()
    }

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
            challenge.reply(BANNED);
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
        // The longest command for `secret` fills the 515-byte datagram with a 10-digit challenge.
        let too_long = "x".repeat(515 - b"\xff\xff\xff\xffrcon 4294967295 \"secret\" ".len() + 1);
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

    /// The info reply: "LAN Party #1" on de_dust2, 16 slots.
    fn info() -> Vec<u8> {
        [
            H,
            b"I\x30",
            b"LAN Party #1\0",
            b"de_dust2\0",
            b"cstrike\0",
            b"Counter-Strike\0",
            b"\x0a\x00",
            b"\x01\x10",
        ]
        .concat()
    }

    /// The players reply: Sarge with 7 points.
    fn players() -> Vec<u8> {
        [
            H,
            b"D\x01",
            b"\x00Sarge\0",
            &7i32.to_le_bytes(),
            &12.5f32.to_le_bytes(),
        ]
        .concat()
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

    fn assert_lan_party(status: Status) {
        assert_eq!(status.name.as_deref(), Some("LAN Party #1"));
        assert_eq!(status.map.as_deref(), Some("de_dust2"));
        assert_eq!(status.max_players, Some(16));
        assert_eq!(status.players.len(), 1);
        assert_eq!(status.players[0].name, "Sarge");
        assert_eq!(status.players[0].score, Some(7));
        assert_eq!(status.players[0].ping, None);
        assert!(status.vars.is_empty());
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
        let challenge = b"\xff\xff\xff\xffA\x01\x02\x03\x04";
        let replies = [&challenge[..], &info(), &challenge[..], &players()];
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
        server.request().await.reply(BANNED);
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
