/*
 * Copyright 2026 Ronny Trommer <ronny@no42.org>
 * SPDX-License-Identifier: MIT
 */

//! The BattlEye client against a scripted server on real UDP sockets, in real time.
//! The server builds and checks its packets with its own code, apart from the crate's,
//! so the two check each other.
//! Every wait on the server side is bounded, so a regression fails instead of hanging.
//!
//! These tests reach what the in-memory fake cannot: the error the operating system
//! reports for a stopped server, a new login to a server that comes back on the same
//! port, and real datagram order.

use std::future::Future;
use std::net::SocketAddr;
use std::time::Duration;

use gcon::{Client, Error, Event, Game};
use tokio::net::UdpSocket;
use tokio::time::{Instant, timeout};

const PASSWORD: &str = "test";
/// The longest any wait may take, unless a test names another bound.
const BOUND: Duration = Duration::from_secs(5);

/// The zlib CRC-32: reflected, polynomial 0xEDB88320.
fn crc32(bytes: &[u8]) -> u32 {
    let mut crc = !0u32;
    for byte in bytes {
        crc ^= u32::from(*byte);
        for _ in 0..8 {
            crc = if crc & 1 == 1 {
                (crc >> 1) ^ 0xEDB8_8320
            } else {
                crc >> 1
            };
        }
    }
    !crc
}

/// A datagram: `BE`, the CRC of the rest as 4 bytes little-endian, `FF`, the payload.
fn datagram(payload: &[u8]) -> Vec<u8> {
    let body = [&[0xff][..], payload].concat();
    [&b"BE"[..], &crc32(&body).to_le_bytes(), &body].concat()
}

/// The payload of a datagram, after the header and the CRC are checked.
fn payload(datagram: &[u8]) -> Vec<u8> {
    assert!(datagram.starts_with(b"BE"), "{datagram:?}");
    let (crc, body) = datagram[2..].split_at(4);
    assert_eq!(crc, crc32(body).to_le_bytes(), "{datagram:?}");
    assert_eq!(body[0], 0xff, "{datagram:?}");
    body[1..].to_vec()
}

fn login_ok() -> Vec<u8> {
    datagram(&[0x00, 0x01])
}

fn answer(seq: u8, text: &str) -> Vec<u8> {
    datagram(&[&[0x01, seq][..], text.as_bytes()].concat())
}

/// Part `index` of `count` of a split answer.
fn part(seq: u8, count: u8, index: u8, text: &str) -> Vec<u8> {
    datagram(&[&[0x01, seq, 0x00, count, index][..], text.as_bytes()].concat())
}

fn message(seq: u8, text: &str) -> Vec<u8> {
    datagram(&[&[0x02, seq][..], text.as_bytes()].concat())
}

#[test]
fn the_crc_matches_a_known_login() {
    let login = [&[0x00][..], PASSWORD.as_bytes()].concat();
    let hex: String = datagram(&login)
        .iter()
        .map(|b| format!("{b:02x}"))
        .collect();
    assert_eq!(hex, "42457fab3dacff0074657374");
}

/// The `players` answer of an Arma 2 library fixture, edited. No DayZ capture exists.
const PLAYERS: &str = "Players on server:\n\
[#] [IP Address]:[Port] [Ping] [GUID] [Name]\n\
--------------------------------------------------\n\
0   76.108.91.78:2304     63   80a5885ebe2420bab5e158a310fcbc7d(OK) Bravo17\n\
1   192.168.0.100:2316    0    80a5885ebe2420bab5e158a310fcbc7e(OK) [TRP] jean michelle (Lobby)\n\
(2 players in total)";

/// `future`, or a panic naming `what` after `limit`.
async fn bounded<T>(what: &str, limit: Duration, future: impl Future<Output = T>) -> T {
    timeout(limit, future)
        .await
        .unwrap_or_else(|_| panic!("{what} did not happen within {limit:?}"))
}

/// The server's end of the session: one UDP socket on `127.0.0.1`.
struct Server {
    socket: UdpSocket,
}

impl Server {
    async fn bind(address: &str) -> Server {
        Server {
            socket: UdpSocket::bind(address).await.unwrap(),
        }
    }

    fn address(&self) -> SocketAddr {
        self.socket.local_addr().unwrap()
    }

    /// The client for this server, with a short timeout.
    fn client(&self) -> Client {
        Client::new(Game::Arma3, &self.address().to_string(), PASSWORD)
            .with_timeout(Duration::from_secs(1))
    }

    /// The next payload and its sender, within `limit`.
    async fn recv_within(&self, limit: Duration) -> (Vec<u8>, SocketAddr) {
        let mut buffer = [0u8; 2048];
        let (len, from) = bounded("a datagram from the client", limit, async {
            self.socket.recv_from(&mut buffer).await.unwrap()
        })
        .await;
        (payload(&buffer[..len]), from)
    }

    async fn recv(&self) -> (Vec<u8>, SocketAddr) {
        self.recv_within(BOUND).await
    }

    async fn send(&self, to: SocketAddr, bytes: &[u8]) {
        self.socket.send_to(bytes, to).await.unwrap();
    }

    /// Reads a login and accepts it. Returns the client's address.
    async fn login_within(&self, limit: Duration) -> SocketAddr {
        let (login, from) = self.recv_within(limit).await;
        assert_eq!(login, [&[0x00][..], PASSWORD.as_bytes()].concat());
        self.send(from, &login_ok()).await;
        from
    }

    async fn login(&self) -> SocketAddr {
        self.login_within(BOUND).await
    }

    /// Reads the command `seq text` and returns the client's address.
    async fn expect_command(&self, seq: u8, text: &str) -> SocketAddr {
        let (command, from) = self.recv().await;
        assert_eq!(command, [&[0x01, seq][..], text.as_bytes()].concat());
        from
    }

    /// Reads the acknowledgement of message `seq`.
    async fn expect_ack(&self, seq: u8) {
        let (ack, _) = self.recv().await;
        assert_eq!(ack, [0x02, seq]);
    }
}

/// The next event, or a panic after `BOUND`.
async fn next(events: &mut gcon::Events) -> Event {
    bounded("an event", BOUND, events.next())
        .await
        .expect("the stream ended")
}

fn line(text: &str) -> Event {
    Event::Line(text.to_string())
}

#[tokio::test]
async fn a_command_runs_over_real_udp() {
    let server = Server::bind("127.0.0.1:0").await;
    let client = server.client();
    let script = async {
        server.login().await;
        let from = server.expect_command(0, "players").await;
        // The parts leave in reverse order, as UDP may deliver them.
        let (head, tail) = PLAYERS.split_at(100);
        server.send(from, &part(0, 2, 1, tail)).await;
        server.send(from, &part(0, 2, 0, head)).await;
    };
    let (status, ()) = tokio::join!(bounded("the status", BOUND, client.status()), script);
    let status = status.unwrap();
    let players: Vec<_> = status
        .players
        .iter()
        .map(|player| (player.name.as_str(), player.ping))
        .collect();
    assert_eq!(
        players,
        [("Bravo17", Some(63)), ("[TRP] jean michelle", Some(0))]
    );
}

#[tokio::test]
async fn pushed_lines_arrive_and_are_acknowledged() {
    let server = Server::bind("127.0.0.1:0").await;
    let mut events = server.client().events();
    let script = async {
        let from = server.login().await;
        server
            .send(from, &message(0, "Player #1 Ann connected"))
            .await;
        server
            .send(from, &message(1, "Player #1 Ann disconnected"))
            .await;
        server.expect_ack(0).await;
        server.expect_ack(1).await;
    };
    let read = async {
        assert_eq!(next(&mut events).await, line("Player #1 Ann connected"));
        assert_eq!(next(&mut events).await, line("Player #1 Ann disconnected"));
    };
    tokio::join!(script, read);
}

#[tokio::test]
async fn an_unanswered_message_is_repeated_and_delivered_once() {
    let server = Server::bind("127.0.0.1:0").await;
    let mut events = server.client().events();
    let script = async {
        let from = server.login().await;
        // Message 0 twice, as a server does when an acknowledgement is lost.
        // Message 1 behind it shows that the repeat made no line.
        server.send(from, &message(0, "once")).await;
        server.send(from, &message(0, "once")).await;
        server.send(from, &message(1, "next")).await;
        server.expect_ack(0).await;
        server.expect_ack(0).await;
        server.expect_ack(1).await;
    };
    let read = async {
        assert_eq!(next(&mut events).await, line("once"));
        assert_eq!(next(&mut events).await, line("next"));
    };
    tokio::join!(script, read);
}

#[tokio::test]
async fn a_stopped_server_is_a_timeout() {
    // Bound, then closed. This passes for a refused port and for a silent one.
    // The come-back test pins the error path.
    let server = Server::bind("127.0.0.1:0").await;
    let client = server.client();
    drop(server);

    let start = Instant::now();
    let result = bounded("an answer", BOUND, client.command("version")).await;
    assert_eq!(result, Err(Error::Timeout));
    // No session comes up, so the call ends at the client's timeout of 1 s.
    // The bound leaves room for a loaded machine and still excludes a second timeout.
    assert!(
        start.elapsed() < Duration::from_millis(1900),
        "{:?}",
        start.elapsed()
    );
}

#[tokio::test]
async fn a_server_that_comes_back_is_found_again() {
    let server = Server::bind("127.0.0.1:0").await;
    let address = server.address().to_string();
    // A timeout far above the bound below, so a slow machine cannot blur the two.
    let client = server.client().with_timeout(Duration::from_secs(3));

    let first = async {
        server.login().await;
        let from = server.expect_command(0, "version").await;
        server.send(from, &answer(0, "1.220")).await;
    };
    let (text, ()) = tokio::join!(
        bounded("the answer", BOUND, client.command("version")),
        first
    );
    assert_eq!(text.unwrap(), "1.220");

    // The server stops. The next send meets an ICMP port unreachable, which the
    // client reports as a timeout without waiting out its 3 s.
    drop(server);
    let start = Instant::now();
    let result = bounded("an answer", BOUND, client.command("version")).await;
    assert_eq!(result, Err(Error::Timeout));
    assert!(
        start.elapsed() < Duration::from_secs(2),
        "the stopped server was not reported at once: {:?}",
        start.elapsed()
    );

    // A new server on the same port. The client logs in again within one retry gap.
    let server = Server::bind(&address).await;
    let script = async {
        server.login_within(Duration::from_secs(10)).await;
        // The new session counts commands from 0 again.
        let from = server.expect_command(0, "version").await;
        server.send(from, &answer(0, "1.220")).await;
    };
    let ask = async {
        loop {
            match bounded("an answer", BOUND, client.command("version")).await {
                Err(Error::Timeout) => {}
                result => return result,
            }
        }
    };
    let ask = bounded("a command on the new session", Duration::from_secs(12), ask);
    let (text, ()) = tokio::join!(ask, script);
    assert_eq!(text.unwrap(), "1.220");
}

#[tokio::test]
async fn a_lost_session_is_followed_by_a_new_login() {
    let server = Server::bind("127.0.0.1:0").await;
    let client = server.client();
    let script = async {
        server.login().await;
        // No answer: the command ends the session, and the client logs in again.
        server.expect_command(0, "version").await;
        // The next datagram is a login, not a repeat of the command.
        server.login().await;
    };
    let call = bounded("an answer", BOUND, client.command("version"));
    let (result, ()) = tokio::join!(call, script);
    assert_eq!(result, Err(Error::Timeout));
}
