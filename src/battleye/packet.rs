/*
 * Copyright 2026 Ronny Trommer <ronny@no42.org>
 * SPDX-License-Identifier: MIT
 */

//! BattlEye datagrams and split answers. No sockets.

use crate::Error;
use crate::reply::MAX_REPLY;

/// The longest password the server takes, in bytes.
pub(crate) const MAX_PASSWORD: usize = 32;
/// The longest command text the server takes, in bytes.
pub(crate) const MAX_COMMAND: usize = 1391;

/// The two bytes that start every datagram.
const MAGIC: [u8; 2] = *b"BE";
/// The byte between the CRC and the payload.
const MARK: u8 = 0xFF;
/// The shortest datagram: magic, CRC, mark and one payload byte.
const MIN_LEN: usize = 8;

const LOGIN: u8 = 0x00;
const COMMAND: u8 = 0x01;
const MESSAGE: u8 = 0x02;

/// The CRC-32 of zlib, bit by bit.
fn crc32(parts: &[&[u8]]) -> u32 {
    let mut crc = !0u32;
    for &byte in parts.iter().copied().flatten() {
        crc ^= u32::from(byte);
        for _ in 0..8 {
            crc = (crc >> 1) ^ (0xEDB8_8320 & (crc & 1).wrapping_neg());
        }
    }
    !crc
}

/// A datagram that carries `payload`.
pub(super) fn encode(payload: &[&[u8]]) -> Vec<u8> {
    let mut summed = vec![&[MARK][..]];
    summed.extend_from_slice(payload);
    let mut out = MAGIC.to_vec();
    out.extend_from_slice(&crc32(&summed).to_le_bytes());
    out.push(MARK);
    for part in payload {
        out.extend_from_slice(part);
    }
    out
}

/// The datagram that logs in with `password`.
pub(crate) fn login(password: &[u8]) -> Vec<u8> {
    encode(&[&[LOGIN], password])
}

/// The datagram for command number `seq`. An empty `text` is a keep-alive.
pub(crate) fn command(seq: u8, text: &[u8]) -> Vec<u8> {
    encode(&[&[COMMAND, seq], text])
}

/// The datagram that acknowledges server message number `seq`.
pub(crate) fn ack(seq: u8) -> Vec<u8> {
    encode(&[&[MESSAGE, seq]])
}

#[derive(Debug, PartialEq)]
pub(crate) enum Packet {
    /// The answer to a login. `true` means accepted.
    Login(bool),
    /// An answer to command `seq`. `part` is `(count, index)` of a split answer.
    Reply {
        seq: u8,
        part: Option<(u8, u8)>,
        text: Vec<u8>,
    },
    /// A line the server pushed, to be acknowledged with `ack(seq)`.
    Message { seq: u8, text: Vec<u8> },
}

/// Reads one datagram from the server.
/// `Error::Protocol` for a wrong header or CRC, an unknown type or a cut packet.
pub(crate) fn decode(datagram: &[u8]) -> Result<Packet, Error> {
    if datagram.len() < MIN_LEN || datagram[..2] != MAGIC || datagram[6] != MARK {
        return Err(Error::Protocol);
    }
    let crc = u32::from_le_bytes([datagram[2], datagram[3], datagram[4], datagram[5]]);
    if crc != crc32(&[&datagram[6..]]) {
        return Err(Error::Protocol);
    }
    match datagram[7..] {
        [LOGIN, 1] => Ok(Packet::Login(true)),
        [LOGIN, 0] => Ok(Packet::Login(false)),
        [COMMAND, seq, 0, count, index, ref text @ ..] => Ok(Packet::Reply {
            seq,
            part: Some((count, index)),
            text: text.to_vec(),
        }),
        [COMMAND, seq, ref text @ ..] if text.first() != Some(&0) => Ok(Packet::Reply {
            seq,
            part: None,
            text: text.to_vec(),
        }),
        [MESSAGE, seq, ref text @ ..] => Ok(Packet::Message {
            seq,
            text: text.to_vec(),
        }),
        _ => Err(Error::Protocol),
    }
}

/// Collects the answer to one command.
#[derive(Default)]
pub(crate) struct Parts {
    /// One slot per part, once the first part has set the count.
    slots: Vec<Option<Vec<u8>>>,
    /// Bytes held in `slots`.
    held: usize,
}

impl Parts {
    /// Adds one `Packet::Reply`. Returns the whole answer once it is complete.
    /// Parts may come in any order. A part that is already held is ignored.
    /// `Error::Protocol` for a count of 0, an index at or above the count, a count that
    /// changes, a plain answer after a part, or an answer above 1 MiB.
    pub(crate) fn push(
        &mut self,
        part: Option<(u8, u8)>,
        text: Vec<u8>,
    ) -> Result<Option<Vec<u8>>, Error> {
        let Some((count, index)) = part else {
            // A plain answer is the whole answer, unless parts came before it.
            return if self.slots.is_empty() {
                Ok(Some(text))
            } else {
                Err(Error::Protocol)
            };
        };
        let (count, index) = (usize::from(count), usize::from(index));
        // A count of 0 has no valid index.
        if index >= count {
            return Err(Error::Protocol);
        }
        if self.slots.is_empty() {
            self.slots = vec![None; count];
        } else if self.slots.len() != count {
            return Err(Error::Protocol);
        }
        if self.slots[index].is_some() {
            return Ok(None);
        }
        self.held += text.len();
        if self.held > MAX_REPLY {
            return Err(Error::Protocol);
        }
        self.slots[index] = Some(text);
        if self.slots.iter().any(Option::is_none) {
            return Ok(None);
        }
        Ok(Some(
            self.slots.iter().flatten().flatten().copied().collect(),
        ))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::battleye::fixtures::*;

    /// A datagram with a valid CRC around `payload`.
    fn datagram(payload: &[u8]) -> Vec<u8> {
        encode(&[payload])
    }

    #[test]
    fn crc_matches_the_standard_check_value() {
        assert_eq!(crc32(&[b"123456789"]), 0xCBF4_3926);
    }

    #[test]
    fn encodes_the_fixtures() {
        assert_eq!(login(b"test"), LOGIN_TEST);
        assert_eq!(command(0, b"players"), COMMAND_PLAYERS_0);
        assert_eq!(command(0, b""), KEEPALIVE_0);
        assert_eq!(command(1, b""), KEEPALIVE_1);
        assert_eq!(ack(7), ACK_7);
        assert_eq!(ack(0), ACK_0);
        assert_eq!(ack(1), ACK_1);
        assert_eq!(ack(2), ACK_2);
        assert_eq!(ack(3), ACK_3);
    }

    #[test]
    fn decodes_the_fixtures() {
        let reply = |seq, part, text: &[u8]| Packet::Reply {
            seq,
            part,
            text: text.to_vec(),
        };
        assert_eq!(decode(&LOGIN_ACCEPTED), Ok(Packet::Login(true)));
        assert_eq!(decode(&LOGIN_REFUSED), Ok(Packet::Login(false)));
        assert_eq!(decode(&REPLY_OK_0), Ok(reply(0, None, b"OK")));
        assert_eq!(decode(&REPLY_HELLO_1), Ok(reply(1, None, b"Hello")));
        assert_eq!(decode(&REPLY_EMPTY_3), Ok(reply(3, None, b"")));
        assert_eq!(decode(&PART_0_OF_2), Ok(reply(0, Some((2, 0)), b"abc")));
        assert_eq!(decode(&PART_1_OF_2), Ok(reply(0, Some((2, 1)), b"def")));
        assert_eq!(
            decode(&MESSAGE_HI_7),
            Ok(Packet::Message {
                seq: 7,
                text: b"hi".to_vec()
            })
        );
    }

    #[test]
    fn refuses_broken_datagrams() {
        let mut bad_crc = REPLY_OK_0;
        bad_crc[3] ^= 1;
        let mut bad_tail = REPLY_OK_0;
        bad_tail[10] ^= 1;
        let mut bad_magic = REPLY_OK_0;
        bad_magic[0] = 0x43;
        let mut bad_mark = REPLY_OK_0;
        bad_mark[6] = 0xFE;
        // A valid CRC over a wrong mark byte.
        let mut wrong_mark = datagram(&[0x01, 0x00, b'O', b'K']);
        wrong_mark[6] = 0xFE;
        let crc = crc32(&[&wrong_mark[6..]]).to_le_bytes();
        wrong_mark[2..6].copy_from_slice(&crc);
        let broken: Vec<Vec<u8>> = vec![
            wrong_mark,
            vec![],
            REPLY_OK_0[..6].to_vec(),
            REPLY_OK_0[..7].to_vec(),
            bad_magic.to_vec(),
            bad_mark.to_vec(),
            bad_crc.to_vec(),
            bad_tail.to_vec(),
            datagram(&[0x03]),
            datagram(&[0x00]),
            datagram(&[0x00, 0x02]),
            datagram(&[0x00, 0x01, 0x00]),
            datagram(&[0x01]),
            datagram(&[0x01, 0x05, 0x00]),
            datagram(&[0x01, 0x05, 0x00, 0x02]),
            datagram(&[0x02]),
        ];
        for bytes in broken {
            assert_eq!(decode(&bytes), Err(Error::Protocol), "{bytes:02x?}");
        }
    }

    #[test]
    fn a_message_without_text_is_empty() {
        assert_eq!(
            decode(&datagram(&[0x02, 0x09])),
            Ok(Packet::Message {
                seq: 9,
                text: vec![]
            })
        );
    }

    #[test]
    fn parts_a_plain_answer_is_complete_at_once() {
        assert_eq!(
            Parts::default().push(None, b"OK".to_vec()),
            Ok(Some(b"OK".to_vec()))
        );
    }

    #[test]
    fn parts_join_in_index_order() {
        let mut parts = Parts::default();
        assert_eq!(parts.push(Some((2, 0)), b"abc".to_vec()), Ok(None));
        assert_eq!(
            parts.push(Some((2, 1)), b"def".to_vec()),
            Ok(Some(b"abcdef".to_vec()))
        );
        let mut parts = Parts::default();
        assert_eq!(parts.push(Some((2, 1)), b"def".to_vec()), Ok(None));
        assert_eq!(
            parts.push(Some((2, 0)), b"abc".to_vec()),
            Ok(Some(b"abcdef".to_vec()))
        );
    }

    #[test]
    fn parts_ignore_a_repeat() {
        let mut parts = Parts::default();
        assert_eq!(parts.push(Some((3, 0)), b"a".to_vec()), Ok(None));
        assert_eq!(parts.push(Some((3, 0)), b"X".to_vec()), Ok(None));
        assert_eq!(parts.push(Some((3, 1)), b"b".to_vec()), Ok(None));
        assert_eq!(
            parts.push(Some((3, 2)), b"c".to_vec()),
            Ok(Some(b"abc".to_vec()))
        );
    }

    #[test]
    fn parts_of_one_are_complete() {
        assert_eq!(
            Parts::default().push(Some((1, 0)), b"abc".to_vec()),
            Ok(Some(b"abc".to_vec()))
        );
    }

    #[test]
    fn parts_refuse_impossible_data() {
        assert_eq!(
            Parts::default().push(Some((0, 0)), vec![]),
            Err(Error::Protocol)
        );
        assert_eq!(
            Parts::default().push(Some((2, 2)), vec![]),
            Err(Error::Protocol)
        );
        let mut parts = Parts::default();
        assert_eq!(parts.push(Some((2, 0)), b"a".to_vec()), Ok(None));
        assert_eq!(
            parts.push(Some((3, 1)), b"b".to_vec()),
            Err(Error::Protocol)
        );
        let mut parts = Parts::default();
        assert_eq!(parts.push(Some((2, 0)), b"a".to_vec()), Ok(None));
        assert_eq!(parts.push(None, b"b".to_vec()), Err(Error::Protocol));
    }

    #[test]
    fn parts_take_an_answer_at_the_limit() {
        let mut parts = Parts::default();
        for index in 0..15 {
            assert_eq!(parts.push(Some((16, index)), vec![b'x'; 65_536]), Ok(None));
        }
        let whole = parts.push(Some((16, 15)), vec![b'x'; 65_536]).unwrap();
        assert_eq!(whole.map(|text| text.len()), Some(MAX_REPLY));
    }

    #[test]
    fn parts_refuse_an_answer_above_the_limit() {
        let mut parts = Parts::default();
        for index in 0..16 {
            assert_eq!(parts.push(Some((17, index)), vec![b'x'; 65_535]), Ok(None));
        }
        assert_eq!(
            parts.push(Some((17, 16)), vec![b'x'; 65_535]),
            Err(Error::Protocol)
        );
    }
}
