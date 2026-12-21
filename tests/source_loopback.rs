/*
 * Copyright 2026 Ronny Trommer <ronny@no42.org>
 * SPDX-License-Identifier: MIT
 */

//! The Source client against a scripted server on real sockets, in real time.
//! RCON runs over a TCP listener and status over a UDP socket, both on `127.0.0.1`.
//! Every wait on the server side is bounded, so a regression fails instead of hanging.

use std::future::Future;
use std::net::SocketAddr;
use std::time::Duration;

use gcon::{Client, Error, Game};
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::{TcpListener, TcpStream, UdpSocket};
use tokio::sync::oneshot;
use tokio::time::{Instant, sleep, timeout};

const AUTH: i32 = 3;
const COMMAND: i32 = 2;
const AUTH_RESPONSE: i32 = 2;
const RESPONSE: i32 = 0;
/// The body of the packet that ends the answer to an end marker.
const MARKER_TAIL: &[u8] = b"\x00\x01\x00\x00";
const H: &[u8] = b"\xff\xff\xff\xff";
/// The longest any server-side wait may take.
const BOUND: Duration = Duration::from_secs(2);

/// `future`, or a panic naming `what` after `BOUND`.
async fn bounded<T>(what: &str, future: impl Future<Output = T>) -> T {
    timeout(BOUND, future)
        .await
        .unwrap_or_else(|_| panic!("the client did not {what} within {BOUND:?}"))
}

fn client(address: &str) -> Client {
    Client::new(Game::OtherSource, address, "secret").with_timeout(Duration::from_secs(1))
}

/// One Source packet: size, id, kind, body and two NUL bytes, all little-endian.
fn encode(id: i32, kind: i32, body: &[u8]) -> Vec<u8> {
    let size = i32::try_from(10 + body.len()).unwrap();
    [
        &size.to_le_bytes()[..],
        &id.to_le_bytes(),
        &kind.to_le_bytes(),
        body,
        &[0, 0],
    ]
    .concat()
}

/// The server's end of one RCON connection.
struct Connection {
    stream: TcpStream,
}

impl Connection {
    async fn accept(listener: &TcpListener) -> Connection {
        let (stream, _) = bounded("connect", listener.accept()).await.unwrap();
        Connection { stream }
    }

    /// The next packet from the client as id, kind and body.
    async fn packet(&mut self) -> (i32, i32, Vec<u8>) {
        let stream = &mut self.stream;
        bounded("send a packet", async move {
            let size = stream.read_i32_le().await.unwrap();
            let mut rest = vec![0u8; usize::try_from(size).unwrap()];
            stream.read_exact(&mut rest).await.unwrap();
            assert!(rest.ends_with(&[0, 0]), "{rest:?}");
            let id = i32::from_le_bytes(rest[..4].try_into().unwrap());
            let kind = i32::from_le_bytes(rest[4..8].try_into().unwrap());
            (id, kind, rest[8..rest.len() - 2].to_vec())
        })
        .await
    }

    async fn send(&mut self, bytes: &[u8]) {
        self.stream.write_all(bytes).await.unwrap();
    }

    /// Reads the password and accepts it the Source 1 way: an empty response value,
    /// then the auth response, as two packets in one write.
    async fn accept_password(&mut self) {
        let (a, kind, body) = self.packet().await;
        assert_eq!((kind, body.as_slice()), (AUTH, &b"secret"[..]));
        let reply = [encode(a, RESPONSE, b""), encode(a, AUTH_RESPONSE, b"")].concat();
        self.send(&reply).await;
    }

    /// Reads `command` and returns its id.
    async fn command(&mut self, command: &str) -> i32 {
        let (c, kind, body) = self.packet().await;
        assert_eq!((kind, body.as_slice()), (COMMAND, command.as_bytes()));
        c
    }

    /// Reads the end marker and answers it the Source 1 way: its mirror, then the tail.
    /// The client sends the marker only after the first reply packet.
    async fn answer_marker(&mut self) {
        let (m, kind, body) = self.packet().await;
        assert_eq!((kind, body.as_slice()), (RESPONSE, &b""[..]));
        let answer = [encode(m, RESPONSE, b""), encode(m, RESPONSE, MARKER_TAIL)].concat();
        self.send(&answer).await;
    }

    /// Serves `command` with `text` as one response value.
    async fn serve(&mut self, command: &str, text: &[u8]) {
        let c = self.command(command).await;
        self.send(&encode(c, RESPONSE, text)).await;
        self.answer_marker().await;
    }
}

async fn listen() -> (TcpListener, String) {
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let address = listener.local_addr().unwrap().to_string();
    (listener, address)
}

#[tokio::test]
async fn source_command_over_tcp() {
    let (listener, address) = listen().await;
    let server = tokio::spawn(async move {
        let mut connection = Connection::accept(&listener).await;
        connection.accept_password().await;
        let c = connection.command("echo hi").await;
        // The first reply packet arrives cut across two writes.
        let first = encode(c, RESPONSE, b"hello ");
        let (head, tail) = first.split_at(7);
        connection.send(head).await;
        sleep(Duration::from_millis(30)).await;
        connection.send(tail).await;
        // The rest of the reply comes before the marker's answer.
        let (m, kind, body) = connection.packet().await;
        assert_eq!((kind, body.as_slice()), (RESPONSE, &b""[..]));
        assert_ne!(m, c);
        let rest = [
            encode(c, RESPONSE, b"world\n"),
            encode(m, RESPONSE, b""),
            encode(m, RESPONSE, MARKER_TAIL),
        ]
        .concat();
        connection.send(&rest).await;
    });
    let text = client(&address).command("echo hi").await;
    server.await.unwrap();
    assert_eq!(text.as_deref(), Ok("hello world\n"));
}

#[tokio::test]
async fn source_two_commands_over_one_connection() {
    let (listener, address) = listen().await;
    let server = tokio::spawn(async move {
        let mut connection = Connection::accept(&listener).await;
        connection.accept_password().await;
        connection.serve("echo one", b"one\n").await;
        // The password is not sent again: the next packet is the command.
        connection.serve("echo two", b"two\n").await;
        // The listener accepts once: a second connection would be a regression.
        let again = timeout(Duration::from_millis(300), listener.accept()).await;
        assert!(again.is_err(), "the client opened a second connection");
    });
    let client = client(&address);
    assert_eq!(client.command("echo one").await.as_deref(), Ok("one\n"));
    assert_eq!(client.command("echo two").await.as_deref(), Ok("two\n"));
    server.await.unwrap();
}

#[tokio::test]
async fn source_reconnects_over_tcp() {
    let (listener, address) = listen().await;
    let (dropped, connection_gone) = oneshot::channel();
    let server = tokio::spawn(async move {
        let mut connection = Connection::accept(&listener).await;
        connection.accept_password().await;
        connection.serve("echo one", b"one\n").await;
        drop(connection);
        dropped.send(()).unwrap();
        // The client opens a new connection and sends the password again.
        let mut connection = Connection::accept(&listener).await;
        connection.accept_password().await;
        connection.serve("echo two", b"two\n").await;
    });
    let client = client(&address);
    assert_eq!(client.command("echo one").await.as_deref(), Ok("one\n"));
    bounded("see the drop", connection_gone).await.unwrap();
    assert_eq!(client.command("echo two").await.as_deref(), Ok("two\n"));
    server.await.unwrap();
}

#[tokio::test]
async fn source_reset_after_the_reply_returns_it_and_reconnects() {
    let (listener, address) = listen().await;
    let server = tokio::spawn(async move {
        let mut connection = Connection::accept(&listener).await;
        connection.accept_password().await;
        let c = connection.command("changelevel de_dust2").await;
        connection
            .send(&encode(c, RESPONSE, b"changing level\n"))
            .await;
        // A close with the marker unread sends a reset, not a clean close.
        // `peek` waits for the marker without reading it.
        bounded("send the marker", connection.stream.peek(&mut [0u8; 1]))
            .await
            .unwrap();
        drop(connection);
        // The client opens a new connection and sends the password again.
        let mut connection = Connection::accept(&listener).await;
        connection.accept_password().await;
        connection.serve("echo two", b"two\n").await;
    });
    let client = client(&address);
    let text = client.command("changelevel de_dust2").await;
    assert_eq!(text.as_deref(), Ok("changing level\n"));
    assert_eq!(client.command("echo two").await.as_deref(), Ok("two\n"));
    server.await.unwrap();
}

#[tokio::test]
async fn source_refused_port_is_a_timeout() {
    // A port that was free a moment ago, so nobody listens on it.
    let (listener, address) = listen().await;
    drop(listener);
    let start = Instant::now();
    let result = Client::new(Game::OtherSource, &address, "secret")
        .command("echo hi")
        .await;
    assert_eq!(result, Err(Error::Timeout));
    // The default timeout is 5 s. A refused connection must not wait for it.
    let elapsed = start.elapsed();
    assert!(elapsed < Duration::from_secs(1), "{elapsed:?}");
}

/// Receives one datagram, checks its bytes and returns its source.
async fn expect(socket: &UdpSocket, bytes: &[u8]) -> SocketAddr {
    let mut buf = vec![0u8; 2048];
    let (len, from) = bounded("send a query", socket.recv_from(&mut buf))
        .await
        .unwrap();
    assert_eq!(&buf[..len], bytes);
    from
}

/// One split fragment: header, id, total, number, size, then the payload.
fn fragment(total: u8, number: u8, payload: &[u8]) -> Vec<u8> {
    let id = 7i32.to_le_bytes();
    let size = 1248i16.to_le_bytes();
    [
        &b"\xfe\xff\xff\xff"[..],
        &id,
        &[total, number],
        &size,
        payload,
    ]
    .concat()
}

#[tokio::test]
async fn source_status_over_udp() {
    let socket = UdpSocket::bind("127.0.0.1:0").await.unwrap();
    let address = socket.local_addr().unwrap().to_string();
    let server = tokio::spawn(async move {
        let from = expect(&socket, &[H, b"TSource Engine Query\0"].concat()).await;
        // The info reply comes split in two fragments.
        let info = [
            H,
            b"I\x11LAN Party #1\0dm_lockdown\0hl2mp\0Half-Life 2 Deathmatch\0\x40\x01\x01\x10",
        ]
        .concat();
        let (head, tail) = info.split_at(20);
        socket.send_to(&fragment(2, 0, head), from).await.unwrap();
        socket.send_to(&fragment(2, 1, tail), from).await.unwrap();
        // The first players request asks for a challenge.
        assert_eq!(expect(&socket, &[H, b"U", H].concat()).await, from);
        socket
            .send_to(&[H, b"A\x01\x02\x03\x04"].concat(), from)
            .await
            .unwrap();
        assert_eq!(
            expect(&socket, &[H, b"U\x01\x02\x03\x04"].concat()).await,
            from
        );
        let players = [
            H,
            b"D\x01\x00Gordon\0",
            &7i32.to_le_bytes(),
            &12.5f32.to_le_bytes(),
        ]
        .concat();
        socket.send_to(&players, from).await.unwrap();
    });
    let status = client(&address).status().await.unwrap();
    server.await.unwrap();
    assert_eq!(status.name.as_deref(), Some("LAN Party #1"));
    assert_eq!(status.map.as_deref(), Some("dm_lockdown"));
    assert_eq!(status.max_players, Some(16));
    assert_eq!(status.players.len(), 1);
    assert_eq!(status.players[0].name, "Gordon");
    assert_eq!(status.players[0].score, Some(7));
}
