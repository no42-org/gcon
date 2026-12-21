/*
 * Copyright 2026 Ronny Trommer <ronny@no42.org>
 * SPDX-License-Identifier: MIT
 */

use crate::error::Error;

const SPLIT_HEADER: &[u8] = b"\xfe\xff\xff\xff";
const SIMPLE_HEADER: &[u8] = b"\xff\xff\xff\xff";
/// Split header (4), id (4), total (1), number (1) and size (2).
/// The size field is not checked, the datagram length decides.
const FRAGMENT_OVERHEAD: usize = 12;
/// Most fragments of one split reply.
const MAX_FRAGMENTS: usize = 32;
/// A compressed payload starts with the size (4) and a checksum (4) before `BZh`.
const BZIP2_OFFSET: usize = 8;

/// The fragments of one split datagram received so far, by number.
struct Pending {
    id: i32,
    parts: Vec<Option<Vec<u8>>>,
}

/// Joins the split datagrams of a Source server. Feed it every datagram of one socket.
#[derive(Default)]
pub(crate) struct Reassembler {
    /// One unfinished message. A fragment with another id replaces it.
    pending: Option<Pending>,
}

impl Reassembler {
    /// A datagram that does not start with `FE FF FF FF` comes back unchanged.
    /// Split datagrams give a whole one when the last fragment arrives, `None` before.
    /// A joined datagram always starts with `FF FF FF FF`, which is added when the
    /// payload lacks it.
    /// `Error::Protocol` for a malformed fragment and for a bzip2 compressed reply.
    pub(crate) fn push(&mut self, datagram: Vec<u8>) -> Result<Option<Vec<u8>>, Error> {
        if !datagram.starts_with(SPLIT_HEADER) {
            return Ok(Some(datagram));
        }
        if datagram.len() < FRAGMENT_OVERHEAD {
            return Err(Error::Protocol);
        }
        let id = i32::from_le_bytes(datagram[4..8].try_into().expect("four bytes"));
        let total = usize::from(datagram[8]);
        let number = usize::from(datagram[9]);
        if !(2..=MAX_FRAGMENTS).contains(&total) || number >= total {
            return Err(Error::Protocol);
        }
        let payload = datagram[FRAGMENT_OVERHEAD..].to_vec();

        let mut pending = match self.pending.take() {
            Some(p) if p.id == id => p,
            _ => Pending {
                id,
                parts: vec![None; total],
            },
        };
        if pending.parts.len() != total {
            return Err(Error::Protocol);
        }
        pending.parts[number].get_or_insert(payload);
        if !pending.parts.iter().all(Option::is_some) {
            self.pending = Some(pending);
            return Ok(None);
        }
        let mut joined: Vec<u8> = pending.parts.into_iter().flatten().flatten().collect();
        // The top bit of the id marks a compressed reply. The bit alone proves nothing,
        // so only the bzip2 magic rejects it.
        let compressed = id < 0;
        if compressed && joined.get(BZIP2_OFFSET..BZIP2_OFFSET + 3) == Some(b"BZh") {
            return Err(Error::Protocol);
        }
        if !joined.starts_with(SIMPLE_HEADER) {
            joined.splice(0..0, SIMPLE_HEADER.iter().copied());
        }
        Ok(Some(joined))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// One split fragment as a Source server sends it.
    fn frag(id: i32, total: u8, number: u8, payload: &[u8]) -> Vec<u8> {
        let mut out = SPLIT_HEADER.to_vec();
        out.extend_from_slice(&id.to_le_bytes());
        out.extend_from_slice(&[total, number, 0xe0, 0x04]);
        out.extend_from_slice(payload);
        out
    }

    #[test]
    fn whole_datagrams_pass_through() {
        let mut r = Reassembler::default();
        for d in [&b"\xff\xff\xff\xffI\x11hi\0"[..], b"plain"] {
            assert_eq!(r.push(d.to_vec()), Ok(Some(d.to_vec())));
        }
    }

    #[test]
    fn fragments_join_in_number_order() {
        for order in [[0, 1, 2], [2, 0, 1], [1, 2, 0]] {
            let parts = [&b"\xff\xff\xff\xffIab"[..], b"cd", b"ef\0"];
            let mut r = Reassembler::default();
            let mut out = None;
            for i in order {
                out = r.push(frag(9, 3, i, parts[i as usize])).unwrap();
            }
            assert_eq!(
                out,
                Some(b"\xff\xff\xff\xffIabcdef\0".to_vec()),
                "{order:?}"
            );
        }
    }

    #[test]
    fn a_repeated_fragment_keeps_the_first_payload() {
        let mut r = Reassembler::default();
        assert_eq!(r.push(frag(1, 2, 0, b"a")), Ok(None));
        assert_eq!(r.push(frag(1, 2, 0, b"x")), Ok(None));
        assert_eq!(
            r.push(frag(1, 2, 1, b"b")),
            Ok(Some(b"\xff\xff\xff\xffab".to_vec()))
        );
    }

    #[test]
    fn a_new_id_drops_the_unfinished_one() {
        let mut r = Reassembler::default();
        assert_eq!(r.push(frag(1, 2, 0, b"a")), Ok(None));
        assert_eq!(r.push(frag(2, 2, 0, b"x")), Ok(None));
        assert_eq!(
            r.push(frag(2, 2, 1, b"y")),
            Ok(Some(b"\xff\xff\xff\xffxy".to_vec()))
        );
    }

    #[test]
    fn the_compression_bit_does_not_stop_plain_fragments() {
        let id = 0x8000_0001u32 as i32;
        let mut r = Reassembler::default();
        assert_eq!(r.push(frag(id, 2, 0, b"\xff\xff\xff\xffIa")), Ok(None));
        assert_eq!(
            r.push(frag(id, 2, 1, b"b")),
            Ok(Some(b"\xff\xff\xff\xffIab".to_vec()))
        );
    }

    #[test]
    fn malformed_fragments_are_protocol_errors() {
        let mut short = frag(1, 2, 0, b"");
        short.pop();
        let mut r = Reassembler::default();
        assert_eq!(r.push(short), Err(Error::Protocol));
        for (total, number) in [(0, 0), (1, 0), (2, 2), (33, 0)] {
            assert_eq!(
                r.push(frag(1, total, number, b"a")),
                Err(Error::Protocol),
                "total {total} number {number}"
            );
        }
        assert_eq!(r.push(frag(1, 2, 0, b"a")), Ok(None));
        assert_eq!(r.push(frag(1, 3, 1, b"b")), Err(Error::Protocol));
    }

    #[test]
    fn a_fragment_with_an_empty_payload_joins() {
        let mut r = Reassembler::default();
        assert_eq!(r.push(frag(1, 2, 0, b"")), Ok(None));
        assert_eq!(
            r.push(frag(1, 2, 1, b"ab")),
            Ok(Some(b"\xff\xff\xff\xffab".to_vec()))
        );
    }

    #[test]
    fn the_largest_split_joins() {
        let mut r = Reassembler::default();
        for i in 0..31 {
            assert_eq!(r.push(frag(1, 32, i, b"a")), Ok(None));
        }
        let mut want = b"\xff\xff\xff\xff".to_vec();
        want.extend([b'a'; 32]);
        assert_eq!(r.push(frag(1, 32, 31, b"a")), Ok(Some(want)));
    }

    #[test]
    fn a_joined_payload_without_the_header_gets_it() {
        let mut r = Reassembler::default();
        assert_eq!(r.push(frag(1, 2, 0, b"Da")), Ok(None));
        assert_eq!(
            r.push(frag(1, 2, 1, b"b")),
            Ok(Some(b"\xff\xff\xff\xffDab".to_vec()))
        );
    }

    const BZIP2: &[u8] = b"\x10\0\0\0\x01\x02\x03\x04BZh9rest";

    #[test]
    fn a_bzip2_payload_is_a_protocol_error() {
        let id = 0x8000_0001u32 as i32;
        let mut r = Reassembler::default();
        assert_eq!(r.push(frag(id, 2, 0, &BZIP2[..6])), Ok(None));
        assert_eq!(r.push(frag(id, 2, 1, &BZIP2[6..])), Err(Error::Protocol));
    }

    #[test]
    fn bzh_without_the_bit_is_data() {
        for id in [1, 0] {
            let mut r = Reassembler::default();
            assert_eq!(r.push(frag(id, 2, 0, &BZIP2[..6])), Ok(None), "id {id}");
            let mut want = b"\xff\xff\xff\xff".to_vec();
            want.extend_from_slice(BZIP2);
            assert_eq!(
                r.push(frag(id, 2, 1, &BZIP2[6..])),
                Ok(Some(want)),
                "id {id}"
            );
        }
    }
}
