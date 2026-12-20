/*
 * Copyright 2026 Ronny Trommer <ronny@no42.org>
 * SPDX-License-Identifier: MIT
 */

//! The Quake client against a scripted server on real UDP sockets, in real time.

use std::net::SocketAddr;
use std::sync::Arc;
use std::time::Duration;

use gcon::{Client, Error, Game};
use tokio::net::UdpSocket;
use tokio::time::sleep;

const PRINT: &[u8] = b"\xff\xff\xff\xffprint\n";
const STATUS: &[u8] = b"\xff\xff\xff\xffstatusResponse\n";

fn print(text: &str) -> Vec<u8> {
    [PRINT, text.as_bytes()].concat()
}

/// What a scripted server does for one request: wait, then send each datagram.
struct Answer {
    delay: Duration,
    datagrams: Vec<Vec<u8>>,
}

fn at_once(datagrams: Vec<Vec<u8>>) -> Answer {
    Answer {
        delay: Duration::ZERO,
        datagrams,
    }
}

/// Serves `socket` in a background task. `script` gets the index of each request.
fn serve(socket: UdpSocket, script: impl Fn(usize) -> Answer + Send + 'static) {
    let socket = Arc::new(socket);
    tokio::spawn(async move {
        let mut buf = vec![0u8; 2048];
        for n in 0.. {
            let Ok((_, from)) = socket.recv_from(&mut buf).await else {
                return;
            };
            let answer = script(n);
            let socket = socket.clone();
            tokio::spawn(async move { reply(&socket, from, answer).await });
        }
    });
}

async fn reply(socket: &UdpSocket, to: SocketAddr, answer: Answer) {
    sleep(answer.delay).await;
    for datagram in answer.datagrams {
        socket.send_to(&datagram, to).await.unwrap();
    }
}

/// A server on a free loopback port and the address to give the client.
async fn server(script: impl Fn(usize) -> Answer + Send + 'static) -> String {
    let socket = UdpSocket::bind("127.0.0.1:0").await.unwrap();
    let address = socket.local_addr().unwrap().to_string();
    serve(socket, script);
    address
}

fn client(address: &str) -> Client {
    Client::new(Game::Quake3, address, "secret").with_timeout(Duration::from_millis(500))
}

#[tokio::test]
async fn command_over_udp() {
    let address = server(|_| at_once(vec![print("hello "), print("world\n")])).await;
    let text = client(&address).command("echo hi").await.unwrap();
    assert_eq!(text, "hello world\n");
}

#[tokio::test]
async fn status_over_udp() {
    let status = [
        STATUS,
        b"\\mapname\\q3dm17\\sv_maxclients\\8\n5 40 \"Anarki\"\n-2 99 \"Sarge\"\n",
    ]
    .concat();
    let address = server(move |_| at_once(vec![status.clone()])).await;
    let status = client(&address).status().await.unwrap();
    assert_eq!(status.map.as_deref(), Some("q3dm17"));
    assert_eq!(status.max_players, Some(8));
    let players: Vec<_> = status
        .players
        .iter()
        .map(|p| (p.name.as_str(), p.score, p.ping))
        .collect();
    assert_eq!(
        players,
        [("Anarki", Some(5), Some(40)), ("Sarge", Some(-2), Some(99))]
    );
}

#[tokio::test]
async fn stopped_server_is_a_timeout() {
    let socket = UdpSocket::bind("127.0.0.1:0").await.unwrap();
    let address = socket.local_addr().unwrap().to_string();
    drop(socket);
    assert_eq!(
        client(&address).command("echo hi").await,
        Err(Error::Timeout)
    );
    // A fresh client, so the status query does not wait for a pacing gap.
    assert!(matches!(
        client(&address).status().await,
        Err(Error::Timeout)
    ));
}

#[tokio::test]
async fn large_status_datagram_is_read_whole() {
    let mut datagram = [STATUS, b"\\mapname\\q3dm17\n"].concat();
    let mut expected = 0;
    loop {
        let line = format!("{expected} 50 \"player-{expected:04}\"\n");
        if datagram.len() + line.len() > 8000 {
            break;
        }
        datagram.extend_from_slice(line.as_bytes());
        expected += 1;
    }
    assert!(
        datagram.len() > 7900,
        "the datagram should be near 8000 bytes"
    );
    let address = server(move |_| at_once(vec![datagram.clone()])).await;
    let status = client(&address).status().await.unwrap();
    assert_eq!(status.players.len(), expected);
    assert_eq!(
        status.players[expected - 1].name,
        format!("player-{:04}", expected - 1)
    );
}

#[tokio::test]
async fn server_on_ipv6() {
    let Ok(socket) = UdpSocket::bind("[::1]:0").await else {
        println!("skipped: this machine has no IPv6 loopback");
        return;
    };
    let port = socket.local_addr().unwrap().port();
    serve(socket, |_| at_once(vec![print("v6\n")]));
    let text = client(&format!("[::1]:{port}")).command("echo hi").await;
    assert_eq!(text.as_deref(), Ok("v6\n"));
}

// `localhost` often resolves to `::1` first, and most servers in scope listen on IPv4 only.
#[tokio::test]
async fn host_name_reaches_an_ipv4_only_server() {
    let address = server(|_| at_once(vec![print("v4\n")])).await;
    let port = address.rsplit(':').next().unwrap();
    let text = client(&format!("localhost:{port}"))
        .command("echo hi")
        .await;
    assert_eq!(text.as_deref(), Ok("v4\n"));
}

#[tokio::test]
async fn unresolvable_host_is_a_timeout() {
    let result = client("no-such-host.invalid").command("echo hi").await;
    assert_eq!(result, Err(Error::Timeout));
}

// Guards one socket per exchange. A client that reused one socket would let the
// second command read the first command's late datagram, and this test would fail.
#[tokio::test]
async fn late_datagram_does_not_reach_the_next_command() {
    let address = server(|n| match n {
        0 => Answer {
            delay: Duration::from_millis(300),
            datagrams: vec![print("first")],
        },
        _ => at_once(vec![print("second")]),
    })
    .await;
    let client =
        Client::new(Game::Quake3, &address, "secret").with_timeout(Duration::from_millis(200));
    assert_eq!(client.command("echo 1").await, Err(Error::Timeout));
    assert_eq!(client.command("echo 2").await.as_deref(), Ok("second"));
}
