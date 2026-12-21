/*
 * Copyright 2026 Ronny Trommer <ronny@no42.org>
 * SPDX-License-Identifier: MIT
 */

//! Server datagrams for the GoldSrc tests.

/// The RCON challenge reply for 42.
pub(crate) const C: &[u8] = b"\xff\xff\xff\xffchallenge rcon 42\n\0";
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
