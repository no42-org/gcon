/*
 * Copyright 2026 Ronny Trommer <ronny@no42.org>
 * SPDX-License-Identifier: MIT
 */

//! The server side of a fake Source connection, for the Source tests of every module.

use super::packet::{AUTH, AUTH_RESPONSE, Decoder, Packet, RESPONSE, encode};
use crate::net::fake::Connection;
use tokio::time::Instant;

/// The next packet the client sends, and when it sent it.
/// Every client write is one whole packet.
pub(crate) async fn packet_at(connection: &mut Connection) -> (Packet, Instant) {
    let received = connection.received().await;
    let mut decoder = Decoder::default();
    decoder.push(&received.bytes);
    let packet = decoder.next().unwrap().expect("a whole packet");
    assert_eq!(decoder.next(), Ok(None), "one packet per write");
    (packet, received.at)
}

pub(crate) async fn packet(connection: &mut Connection) -> Packet {
    packet_at(connection).await.0
}

/// Reads the auth packet, checks it, and accepts the password the Source 1 way:
/// an empty response value, then the auth response. Returns the auth id.
pub(crate) async fn serve_auth(connection: &mut Connection) -> i32 {
    let auth = packet(connection).await;
    assert_eq!((auth.kind, auth.body.as_slice()), (AUTH, &b"secret"[..]));
    connection.send(&encode(auth.id, RESPONSE, b""));
    connection.send(&encode(auth.id, AUTH_RESPONSE, b""));
    auth.id
}
