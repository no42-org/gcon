/*
 * Copyright 2026 Ronny Trommer <ronny@no42.org>
 * SPDX-License-Identifier: MIT
 */

//! Server datagrams for the GoldSrc tests, and the check of the status they describe.

use crate::status::Status;

const H: &[u8] = b"\xff\xff\xff\xff";

/// The RCON challenge reply for 42.
pub(crate) const C: &[u8] = b"\xff\xff\xff\xffchallenge rcon 42\n\0";
/// The A2S challenge reply with the bytes 1, 2, 3, 4.
pub(crate) const CH: &[u8] = b"\xff\xff\xff\xffA\x01\x02\x03\x04";
/// The ban notice a banned address gets for every packet.
pub(crate) const BAN_NOTICE: &[u8] = b"\xff\xff\xff\xfflYou have been banned from this server.\n\0";

/// A console text datagram.
pub(crate) fn print(text: &str) -> Vec<u8> {
    [b"\xff\xff\xff\xffl", text.as_bytes(), b"\0\0"].concat()
}

/// Fragment `index` of `total` of split datagram `id`.
pub(crate) fn frag(id: i32, index: u8, total: u8, payload: &[u8]) -> Vec<u8> {
    let mut out = b"\xfe\xff\xff\xff".to_vec();
    out.extend_from_slice(&id.to_le_bytes());
    out.push(index << 4 | total);
    out.extend_from_slice(payload);
    out
}

/// The new info reply: "LAN Party #1" on de_dust2, 16 slots.
pub(crate) fn info() -> Vec<u8> {
    [
        H,
        b"I\x30",
        b"LAN Party #1\0",
        b"de_dust2\0",
        b"cstrike\0",
        b"Counter-Strike\0",
        b"\x0a\x00",
        b"\x05\x10\x00dl\x00\x01",
        b"1.1.2.7\0",
        b"\x80\x87\x69",
    ]
    .concat()
}

/// The old info reply for the same server.
pub(crate) fn old() -> Vec<u8> {
    [
        H,
        b"m",
        b"10.0.0.5:27015\0",
        b"LAN Party #1\0",
        b"de_dust2\0",
        b"cstrike\0",
        b"Counter-Strike\0",
        b"\x05\x10\x30dl\x00\x00\x01\x00",
    ]
    .concat()
}

/// The players reply: Sarge with 7, J\u{f6}rg with -3.
pub(crate) fn players() -> Vec<u8> {
    [
        H,
        b"D\x02",
        b"\x00Sarge\0",
        &7i32.to_le_bytes(),
        &12.5f32.to_le_bytes(),
        b"\x01J\xc3\xb6rg\0",
        &(-3i32).to_le_bytes(),
        &0f32.to_le_bytes(),
    ]
    .concat()
}

/// Asserts that `status` is what `info` or `old`, then `players`, describe.
pub(crate) fn assert_lan_party(status: Status) {
    assert_eq!(status.name.as_deref(), Some("LAN Party #1"));
    assert_eq!(status.map.as_deref(), Some("de_dust2"));
    assert_eq!(status.max_players, Some(16));
    let players: Vec<_> = status
        .players
        .iter()
        .map(|p| (p.name.as_str(), p.score, p.ping))
        .collect();
    assert_eq!(
        players,
        [("Sarge", Some(7), None), ("J\u{f6}rg", Some(-3), None)]
    );
    assert!(status.vars.is_empty());
}
