/*
 * Copyright 2026 Ronny Trommer <ronny@no42.org>
 * SPDX-License-Identifier: MIT
 */

use crate::error::Error;

const SPLIT_HEADER: &[u8] = b"\xfe\xff\xff\xff";
/// Split header (4), id (4), index and total (1).
const FRAGMENT_OVERHEAD: usize = 9;

/// The fragments of one split datagram received so far, by index.
struct Pending {
    id: i32,
    parts: Vec<Option<Vec<u8>>>,
}

/// Joins split datagrams. Feed it every datagram of one socket.
#[derive(Default)]
pub(crate) struct Reassembler {
    /// One unfinished message. A fragment with another id replaces it.
    pending: Option<Pending>,
}

impl Reassembler {
    /// A whole datagram when `datagram` is one, or completes a split one. `None` while
    /// fragments are missing. `Error::Protocol` for a malformed fragment.
    pub(crate) fn push(&mut self, datagram: Vec<u8>) -> Result<Option<Vec<u8>>, Error> {
        if !datagram.starts_with(SPLIT_HEADER) {
            return Ok(Some(datagram));
        }
        if datagram.len() < FRAGMENT_OVERHEAD {
            return Err(Error::Protocol);
        }
        let id = i32::from_le_bytes(datagram[4..8].try_into().expect("four bytes"));
        let index = usize::from(datagram[8] >> 4);
        let total = usize::from(datagram[8] & 0x0f);
        // The server splits only into 2 to 15 fragments.
        if !(2..=15).contains(&total) || index >= total {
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
        pending.parts[index].get_or_insert(payload);
        if pending.parts.iter().all(Option::is_some) {
            // The outer `flatten` drops the empty slots, of which there are none now.
            // The inner one joins the fragment bytes.
            return Ok(Some(
                pending.parts.into_iter().flatten().flatten().collect(),
            ));
        }
        self.pending = Some(pending);
        Ok(None)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn frag(id: i32, index: u8, total: u8, payload: &[u8]) -> Vec<u8> {
        let mut out = SPLIT_HEADER.to_vec();
        out.extend_from_slice(&id.to_le_bytes());
        out.push(index << 4 | total);
        out.extend_from_slice(payload);
        out
    }

    #[test]
    fn whole_datagrams_pass_through() {
        let mut r = Reassembler::default();
        assert_eq!(
            r.push(b"\xff\xff\xff\xfflhi\0\0".to_vec()),
            Ok(Some(b"\xff\xff\xff\xfflhi\0\0".to_vec()))
        );
    }

    #[test]
    fn fragments_join_in_index_order() {
        for order in [[0, 1, 2], [2, 0, 1], [1, 2, 0]] {
            let parts = [&b"\xff\xff\xff\xfflab"[..], b"cd", b"ef\0\0"];
            let mut r = Reassembler::default();
            let mut out = None;
            for i in order {
                out = r.push(frag(9, i, 3, parts[i as usize])).unwrap();
            }
            assert_eq!(
                out,
                Some(b"\xff\xff\xff\xfflabcdef\0\0".to_vec()),
                "{order:?}"
            );
        }
    }

    #[test]
    fn a_repeated_fragment_changes_nothing() {
        let mut r = Reassembler::default();
        assert_eq!(r.push(frag(1, 0, 2, b"a")), Ok(None));
        assert_eq!(r.push(frag(1, 0, 2, b"a")), Ok(None));
        assert_eq!(r.push(frag(1, 1, 2, b"b")), Ok(Some(b"ab".to_vec())));
    }

    #[test]
    fn a_repeated_fragment_keeps_the_first_payload() {
        let mut r = Reassembler::default();
        assert_eq!(r.push(frag(1, 0, 2, b"a")), Ok(None));
        assert_eq!(r.push(frag(1, 0, 2, b"x")), Ok(None));
        assert_eq!(r.push(frag(1, 1, 2, b"b")), Ok(Some(b"ab".to_vec())));
    }

    #[test]
    fn an_empty_fragment_is_accepted() {
        let mut r = Reassembler::default();
        assert_eq!(r.push(frag(1, 0, 2, b"")), Ok(None));
        assert_eq!(r.push(frag(1, 1, 2, b"b")), Ok(Some(b"b".to_vec())));
    }

    #[test]
    fn fifteen_fragments_join() {
        let mut r = Reassembler::default();
        for i in 0..14 {
            assert_eq!(r.push(frag(1, i, 15, &[b'a' + i])), Ok(None));
        }
        assert_eq!(
            r.push(frag(1, 14, 15, b"o")),
            Ok(Some(b"abcdefghijklmno".to_vec()))
        );
    }

    #[test]
    fn a_new_id_drops_the_unfinished_one() {
        let mut r = Reassembler::default();
        assert_eq!(r.push(frag(1, 0, 2, b"a")), Ok(None));
        assert_eq!(r.push(frag(2, 0, 2, b"x")), Ok(None));
        assert_eq!(r.push(frag(2, 1, 2, b"y")), Ok(Some(b"xy".to_vec())));
    }

    #[test]
    fn a_changed_total_is_a_protocol_error() {
        let mut r = Reassembler::default();
        assert_eq!(r.push(frag(1, 0, 2, b"a")), Ok(None));
        assert_eq!(r.push(frag(1, 1, 3, b"b")), Err(Error::Protocol));
    }

    #[test]
    fn malformed_fragments_are_protocol_errors() {
        let mut r = Reassembler::default();
        for bad in [
            b"\xfe\xff\xff\xff\x01\0\0".to_vec(),
            frag(1, 0, 0, b"a"),
            frag(1, 2, 2, b"a"),
            frag(1, 0, 1, b"a"),
        ] {
            assert_eq!(r.push(bad.clone()), Err(Error::Protocol), "{bad:?}");
        }
    }
}
