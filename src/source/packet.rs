/*
 * Copyright 2026 Ronny Trommer <ronny@no42.org>
 * SPDX-License-Identifier: MIT
 */

use crate::error::Error;
use crate::reply::MAX_REPLY;

pub(crate) const AUTH: i32 = 3;
pub(crate) const COMMAND: i32 = 2;
pub(crate) const AUTH_RESPONSE: i32 = 2;
pub(crate) const RESPONSE: i32 = 0;
/// The longest body a client may send without risking a ban.
pub(crate) const MAX_BODY: usize = 1010;
/// The body of the packet that ends the answer to an end marker.
pub(crate) const MARKER_TAIL: &[u8] = b"\x00\x01\x00\x00";

/// Id (4), kind (4) and the two NUL terminators (2).
const MIN_SIZE: usize = 10;
/// The server may send bodies of up to `MAX_REPLY` bytes.
const MAX_SIZE: usize = MAX_REPLY + MIN_SIZE;

#[derive(Debug, PartialEq)]
pub(crate) struct Packet {
    pub id: i32,
    pub kind: i32,
    pub body: Vec<u8>,
}

/// The wire form of one packet: size, id, kind, body and two NUL bytes.
pub(crate) fn encode(id: i32, kind: i32, body: &[u8]) -> Vec<u8> {
    let size = i32::try_from(MIN_SIZE + body.len()).expect("the caller limits the body");
    let mut out = Vec::with_capacity(4 + MIN_SIZE + body.len());
    out.extend_from_slice(&size.to_le_bytes());
    out.extend_from_slice(&id.to_le_bytes());
    out.extend_from_slice(&kind.to_le_bytes());
    out.extend_from_slice(body);
    out.extend_from_slice(&[0, 0]);
    out
}

/// Cuts the server's byte stream into packets.
#[derive(Default)]
pub(crate) struct Decoder {
    buffer: Vec<u8>,
}

impl Decoder {
    pub(crate) fn push(&mut self, bytes: &[u8]) {
        self.buffer.extend_from_slice(bytes);
    }

    /// Whether no pushed bytes are left over, not even part of a packet.
    pub(crate) fn is_empty(&self) -> bool {
        self.buffer.is_empty()
    }

    /// The next whole packet, or `None` until more bytes come.
    /// `Error::Protocol` for a size below 10 or above 1 MiB + 10, or a packet
    /// that does not end in two NUL bytes. Checked as soon as the size is known.
    pub(crate) fn next(&mut self) -> Result<Option<Packet>, Error> {
        let Some(size_bytes) = self.buffer.first_chunk::<4>() else {
            return Ok(None);
        };
        let size = usize::try_from(i32::from_le_bytes(*size_bytes))
            .ok()
            .filter(|size| (MIN_SIZE..=MAX_SIZE).contains(size))
            .ok_or(Error::Protocol)?;
        if self.buffer.len() < 4 + size {
            return Ok(None);
        }
        let rest: Vec<u8> = self.buffer.drain(..4 + size).skip(4).collect();
        let (fields, body) = rest.split_at(8);
        let Some(body) = body.strip_suffix(&[0, 0]) else {
            return Err(Error::Protocol);
        };
        Ok(Some(Packet {
            id: i32::from_le_bytes(fields[..4].try_into().expect("four bytes")),
            kind: i32::from_le_bytes(fields[4..].try_into().expect("four bytes")),
            body: body.to_vec(),
        }))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn encode_layout() {
        assert_eq!(
            encode(7, AUTH, b"pw"),
            b"\x0c\0\0\0\x07\0\0\0\x03\0\0\0pw\0\0"
        );
        assert_eq!(
            encode(1, RESPONSE, b""),
            b"\x0a\0\0\0\x01\0\0\0\0\0\0\0\0\0"
        );
    }

    #[test]
    fn decode_whole_packets() {
        let mut d = Decoder::default();
        d.push(&encode(7, RESPONSE, b"hello\n"));
        assert_eq!(
            d.next(),
            Ok(Some(Packet {
                id: 7,
                kind: RESPONSE,
                body: b"hello\n".to_vec()
            }))
        );
        assert_eq!(d.next(), Ok(None));
    }

    #[test]
    fn failed_auth_id_is_minus_one() {
        let mut d = Decoder::default();
        d.push(b"\x0a\0\0\0\xff\xff\xff\xff\x02\0\0\0\0\0");
        assert_eq!(d.next().map(|p| p.map(|p| p.id)), Ok(Some(-1)));
    }

    #[test]
    fn marker_tail_keeps_its_nul_bytes() {
        let mut d = Decoder::default();
        d.push(&encode(3, RESPONSE, MARKER_TAIL));
        assert_eq!(
            d.next().map(|p| p.map(|p| p.body)),
            Ok(Some(MARKER_TAIL.to_vec()))
        );
    }

    fn two_packets() -> (Vec<u8>, [Packet; 2]) {
        let mut wire = encode(1, RESPONSE, b"one");
        wire.extend(encode(2, RESPONSE, b"two!"));
        let packets = [
            Packet {
                id: 1,
                kind: RESPONSE,
                body: b"one".to_vec(),
            },
            Packet {
                id: 2,
                kind: RESPONSE,
                body: b"two!".to_vec(),
            },
        ];
        (wire, packets)
    }

    fn drain(d: &mut Decoder, out: &mut Vec<Packet>) {
        while let Some(p) = d.next().unwrap() {
            out.push(p);
        }
    }

    #[test]
    fn every_cut_point_gives_the_same_packets() {
        let (wire, expected) = two_packets();
        for cut in 0..=wire.len() {
            let mut d = Decoder::default();
            let mut got = Vec::new();
            d.push(&wire[..cut]);
            drain(&mut d, &mut got);
            d.push(&wire[cut..]);
            drain(&mut d, &mut got);
            assert_eq!(got, expected, "cut at {cut}");
        }
    }

    #[test]
    fn one_byte_at_a_time() {
        let (wire, expected) = two_packets();
        let mut d = Decoder::default();
        let mut got = Vec::new();
        for byte in &wire {
            d.push(&[*byte]);
            drain(&mut d, &mut got);
        }
        assert_eq!(got, expected);
    }

    #[test]
    fn a_cs2_sized_packet() {
        let body = vec![b'x'; 361_350];
        let mut d = Decoder::default();
        d.push(&encode(5, RESPONSE, &body));
        assert_eq!(d.next().map(|p| p.map(|p| p.body)), Ok(Some(body)));
    }

    #[test]
    fn bad_sizes_are_protocol_errors() {
        for size in [9i32, -1, (1 << 20) + 11] {
            let mut d = Decoder::default();
            d.push(&size.to_le_bytes());
            assert_eq!(d.next(), Err(Error::Protocol), "size {size}");
        }
        let mut d = Decoder::default();
        d.push(&10i32.to_le_bytes());
        assert_eq!(d.next(), Ok(None));
        let mut d = Decoder::default();
        d.push(&((1i32 << 20) + 10).to_le_bytes());
        assert_eq!(d.next(), Ok(None));
    }

    #[test]
    fn missing_terminators_are_a_protocol_error() {
        let mut d = Decoder::default();
        d.push(b"\x0c\0\0\0\x01\0\0\0\0\0\0\0abxy");
        assert_eq!(d.next(), Err(Error::Protocol));
    }
}
