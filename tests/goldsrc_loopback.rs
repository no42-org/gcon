/*
 * Copyright 2026 Ronny Trommer <ronny@no42.org>
 * SPDX-License-Identifier: MIT
 */

//! The GoldSrc client against a scripted server on real UDP sockets, in real time.
//! GoldSrc servers answer on the socket that asked, so these servers check the
//! bytes and the source address of every request.

use std::net::SocketAddr;
use std::time::Duration;

use gcon::{Client, Game};
use tokio::net::UdpSocket;

const H: &[u8] = b"\xff\xff\xff\xff";

fn client(address: &str) -> Client {
    Client::new(Game::HalfLife, address, "secret").with_timeout(Duration::from_millis(500))
}

/// Receives one datagram, checks its bytes and returns its source.
async fn expect(socket: &UdpSocket, bytes: &[u8]) -> SocketAddr {
    let mut buf = vec![0u8; 2048];
    let (len, from) = socket.recv_from(&mut buf).await.unwrap();
    assert_eq!(&buf[..len], bytes);
    from
}

async fn bind() -> (UdpSocket, String) {
    let socket = UdpSocket::bind("127.0.0.1:0").await.unwrap();
    let address = socket.local_addr().unwrap().to_string();
    (socket, address)
}

#[tokio::test]
async fn goldsrc_command_over_udp() {
    let (socket, address) = bind().await;
    let server = tokio::spawn(async move {
        let from = expect(&socket, &[H, b"challenge rcon\n"].concat()).await;
        let challenge = [H, b"challenge rcon 42\n\0"].concat();
        socket.send_to(&challenge, from).await.unwrap();
        let command = [H, b"rcon 42 \"secret\" echo hi"].concat();
        // The server only knows the challenge's address, so the command must match it.
        assert_eq!(expect(&socket, &command).await, from);
        socket
            .send_to(&[H, b"lhello \0\0"].concat(), from)
            .await
            .unwrap();
        socket
            .send_to(&[H, b"lworld\n\0\0"].concat(), from)
            .await
            .unwrap();
    });
    let text = client(&address).command("echo hi").await.unwrap();
    server.await.unwrap();
    assert_eq!(text, "hello world\n");
}

#[tokio::test]
async fn goldsrc_status_over_udp() {
    let (socket, address) = bind().await;
    let server = tokio::spawn(async move {
        let from = expect(&socket, &[H, b"TSource Engine Query\0"].concat()).await;
        let info = [
            H,
            b"I\x30LAN Party #1\0de_dust2\0cstrike\0Counter-Strike\0\x0a\x00\x01\x10",
        ]
        .concat();
        socket.send_to(&info, from).await.unwrap();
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
            b"D\x01\x00Sarge\0",
            &7i32.to_le_bytes(),
            &12.5f32.to_le_bytes(),
        ]
        .concat();
        socket.send_to(&players, from).await.unwrap();
    });
    let status = client(&address).status().await.unwrap();
    server.await.unwrap();
    assert_eq!(status.name.as_deref(), Some("LAN Party #1"));
    assert_eq!(status.map.as_deref(), Some("de_dust2"));
    assert_eq!(status.max_players, Some(16));
    assert_eq!(status.players.len(), 1);
    assert_eq!(status.players[0].name, "Sarge");
    assert_eq!(status.players[0].score, Some(7));
}
