/*
 * Copyright 2026 Ronny Trommer <ronny@no42.org>
 * SPDX-License-Identifier: MIT
 */

//! Whole datagrams from library tests and one live Arma 3 capture,
//! and builders for other datagrams.

use super::packet;
use crate::net::fake::{self, FakeServer};

/// A datagram with a valid CRC around `payload`.
pub(crate) fn datagram(payload: &[u8]) -> Vec<u8> {
    packet::encode(&[payload])
}

/// The plain answer `text` to command `seq`.
pub(crate) fn reply(seq: u8, text: &[u8]) -> Vec<u8> {
    datagram(&[&[1, seq], text].concat())
}

/// Part `index` of `count` of the answer to command `seq`.
pub(crate) fn part(seq: u8, count: u8, index: u8, text: &[u8]) -> Vec<u8> {
    datagram(&[&[1, seq, 0, count, index], text].concat())
}

/// Server message number `seq`.
pub(crate) fn message(seq: u8, text: &str) -> Vec<u8> {
    datagram(&[&[2, seq], text.as_bytes()].concat())
}

/// Waits for the login packet of the password `test` to 10.0.0.5:2306 and accepts it.
/// The returned request reaches the socket of that login.
pub(crate) async fn accept_login(server: &mut FakeServer) -> fake::Request {
    let login = server.request().await;
    assert_eq!(login.bytes, LOGIN_TEST);
    assert_eq!((login.host.as_str(), login.port), ("10.0.0.5", 2306));
    assert!(login.reply(&LOGIN_ACCEPTED));
    login
}

/// `login(b"test")`.
pub(crate) const LOGIN_TEST: [u8; 12] = [
    0x42, 0x45, 0x7f, 0xab, 0x3d, 0xac, 0xff, 0x00, 0x74, 0x65, 0x73, 0x74,
];

pub(crate) const LOGIN_ACCEPTED: [u8; 9] = [0x42, 0x45, 0x69, 0xdd, 0xde, 0x36, 0xff, 0x00, 0x01];

pub(crate) const LOGIN_REFUSED: [u8; 9] = [0x42, 0x45, 0xff, 0xed, 0xd9, 0x41, 0xff, 0x00, 0x00];

/// The command `players`, number 0.
pub(crate) const COMMAND_PLAYERS_0: [u8; 16] = [
    0x42, 0x45, 0xf9, 0x37, 0x94, 0xae, 0xff, 0x01, 0x00, 0x70, 0x6c, 0x61, 0x79, 0x65, 0x72, 0x73,
];

pub(crate) const KEEPALIVE_0: [u8; 9] = [0x42, 0x45, 0xbe, 0xdc, 0xc2, 0x58, 0xff, 0x01, 0x00];

pub(crate) const KEEPALIVE_1: [u8; 9] = [0x42, 0x45, 0x28, 0xec, 0xc5, 0x2f, 0xff, 0x01, 0x01];

/// The answer `OK` to command 0.
pub(crate) const REPLY_OK_0: [u8; 11] = [
    0x42, 0x45, 0x26, 0x9c, 0x15, 0x22, 0xff, 0x01, 0x00, 0x4f, 0x4b,
];

/// The answer `Hello` to command 1.
pub(crate) const REPLY_HELLO_1: [u8; 14] = [
    0x42, 0x45, 0x01, 0x7f, 0xb1, 0x1f, 0xff, 0x01, 0x01, 0x48, 0x65, 0x6c, 0x6c, 0x6f,
];

pub(crate) const REPLY_EMPTY_3: [u8; 9] = [0x42, 0x45, 0x04, 0x8d, 0xcb, 0xc1, 0xff, 0x01, 0x03];

/// Part 0 of 2 of the answer to command 0, text `abc`.
pub(crate) const PART_0_OF_2: [u8; 15] = [
    0x42, 0x45, 0xcb, 0xd3, 0x49, 0xd3, 0xff, 0x01, 0x00, 0x00, 0x02, 0x00, 0x61, 0x62, 0x63,
];

/// Part 1 of 2 of the answer to command 0, text `def`.
pub(crate) const PART_1_OF_2: [u8; 15] = [
    0x42, 0x45, 0x0d, 0x14, 0x15, 0x52, 0xff, 0x01, 0x00, 0x00, 0x02, 0x01, 0x64, 0x65, 0x66,
];

/// The server message `hi`, number 7.
pub(crate) const MESSAGE_HI_7: [u8; 11] = [
    0x42, 0x45, 0xcc, 0xd6, 0x4a, 0x3a, 0xff, 0x02, 0x07, 0x68, 0x69,
];

pub(crate) const ACK_7: [u8; 9] = [0x42, 0x45, 0xde, 0x1a, 0x8b, 0xed, 0xff, 0x02, 0x07];

/// Live Arma 3 capture.
pub(crate) const ACK_0: [u8; 9] = [0x42, 0x45, 0x7d, 0x8f, 0xef, 0x73, 0xff, 0x02, 0x00];

/// Live Arma 3 capture.
pub(crate) const ACK_1: [u8; 9] = [0x42, 0x45, 0xeb, 0xbf, 0xe8, 0x04, 0xff, 0x02, 0x01];

/// Live Arma 3 capture.
pub(crate) const ACK_2: [u8; 9] = [0x42, 0x45, 0x51, 0xee, 0xe1, 0x9d, 0xff, 0x02, 0x02];

/// Live Arma 3 capture.
pub(crate) const ACK_3: [u8; 9] = [0x42, 0x45, 0xc7, 0xde, 0xe6, 0xea, 0xff, 0x02, 0x03];

/// A `players` answer with six rows. One player is named `(3 players in total)`.
pub(crate) const PLAYERS: &str = concat!(
    "Players on server:\n",
    "[#] [IP Address]:[Port] [Ping] [GUID] [Name]\n",
    "--------------------------------------------------\n",
    "0   76.108.91.78:2304     63   80a5885ebe2420bab5e158a310fcbc7d(OK) Bravo17\n",
    "1   192.168.0.100:2316    0    80a5885ebe2420bab5e158a310fcbc7e(OK) [TRP] jean michelle (Lobby)\n",
    "2   111.22.3.4:2316       47   80a50000000000000000000000fcbc7d(?)  bob\n",
    "8   111.222.200.50:2304   -1   73c5e50a7860475f0000000000000000(?)  Max (Lobby)\n",
    "12  90.0.216.144:2304     -1   - babasss (Lobby)\n",
    "13  10.0.0.9:2304         12   80a5885ebe2420bab5e158a310fcbc7f(OK) (3 players in total)\n",
    "(6 players in total)",
);

/// A `players` answer without players.
pub(crate) const PLAYERS_EMPTY: &str = concat!(
    "Players on server:\n",
    "[#] [IP Address]:[Port] [Ping] [GUID] [Name]\n",
    "--------------------------------------------------\n",
    "(0 players in total)",
);
