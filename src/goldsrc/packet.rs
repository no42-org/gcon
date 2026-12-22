/*
 * Copyright 2026 Ronny Trommer <ronny@no42.org>
 * SPDX-License-Identifier: MIT
 */

use crate::error::Error;
use crate::text::without_trailing_nuls;

/// Longest `rcon` datagram every server answers. ReHLDS answers 515 bytes,
/// Valve's HLDS build 10211 only 514.
pub(crate) const MAX_DATAGRAM: usize = 514;
/// Longest decimal `u32`.
pub(crate) const MAX_CHALLENGE_DIGITS: usize = 10;

const HEADER: &[u8] = b"\xff\xff\xff\xff";
const CHALLENGE_PREFIX: &[u8] = b"challenge rcon ";

/// The datagram that asks the server for an RCON challenge.
pub(crate) const CHALLENGE_REQUEST: &[u8] = b"\xff\xff\xff\xffchallenge rcon\n";

/// A whole datagram from the server on an RCON socket, classified.
#[derive(Debug, PartialEq)]
pub(crate) enum Datagram<'a> {
    Challenge(u32),
    /// Console text, without the header and the trailing NULs.
    Print(&'a [u8]),
    /// The server refused the challenge and ran nothing.
    Reject,
}

/// `Error::Protocol` for any other datagram.
pub(crate) fn parse(datagram: &[u8]) -> Result<Datagram<'_>, Error> {
    let body = datagram.strip_prefix(HEADER).ok_or(Error::Protocol)?;
    if let Some(rest) = body.strip_prefix(CHALLENGE_PREFIX) {
        let rest = without_trailing_nuls(rest);
        let digits = rest.strip_suffix(b"\n").unwrap_or(rest);
        if !digits.iter().all(u8::is_ascii_digit) {
            return Err(Error::Protocol);
        }
        let number = std::str::from_utf8(digits).map_err(|_| Error::Protocol)?;
        return number
            .parse()
            .map(Datagram::Challenge)
            .map_err(|_| Error::Protocol);
    }
    match body.split_first() {
        Some((b'l', text)) => Ok(Datagram::Print(without_trailing_nuls(text))),
        Some((b'9', _)) => Ok(Datagram::Reject),
        _ => Err(Error::Protocol),
    }
}

/// The datagram that runs `command` on the server.
pub(crate) fn command(challenge: u32, password: &[u8], command: &[u8]) -> Vec<u8> {
    let mut out = HEADER.to_vec();
    out.extend_from_slice(format!("rcon {challenge} \"").as_bytes());
    out.extend_from_slice(password);
    out.extend_from_slice(b"\" ");
    out.extend_from_slice(command);
    out
}

/// Whether the datagram stays within `MAX_DATAGRAM` for every possible challenge.
pub(crate) fn command_fits(password: &[u8], command: &[u8]) -> bool {
    // header, "rcon ", challenge, ' ', '"', password, '"', ' ', command
    HEADER.len() + 5 + MAX_CHALLENGE_DIGITS + 2 + password.len() + 2 + command.len() <= MAX_DATAGRAM
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn challenge_reply() {
        assert_eq!(
            parse(b"\xff\xff\xff\xffchallenge rcon 1234567890\n\0"),
            Ok(Datagram::Challenge(1234567890))
        );
        assert_eq!(
            parse(b"\xff\xff\xff\xffchallenge rcon 7\n"),
            Ok(Datagram::Challenge(7))
        );
    }

    #[test]
    fn challenge_bounds() {
        assert_eq!(
            parse(b"\xff\xff\xff\xffchallenge rcon 4294967295\n\0"),
            Ok(Datagram::Challenge(u32::MAX))
        );
        assert_eq!(
            parse(b"\xff\xff\xff\xffchallenge rcon 4294967296\n\0"),
            Err(Error::Protocol)
        );
    }

    #[test]
    fn print_drops_the_header_and_the_nuls() {
        assert_eq!(
            parse(b"\xff\xff\xff\xfflhello\n\0\0"),
            Ok(Datagram::Print(b"hello\n"))
        );
        assert_eq!(parse(b"\xff\xff\xff\xffl\0\0"), Ok(Datagram::Print(b"")));
        assert_eq!(
            parse(b"\xff\xff\xff\xfflbanned\n\0"),
            Ok(Datagram::Print(b"banned\n"))
        );
        assert_eq!(parse(b"\xff\xff\xff\xffl"), Ok(Datagram::Print(b"")));
    }

    #[test]
    fn reject() {
        assert_eq!(
            parse(b"\xff\xff\xff\xff9No challenge for your address.\n\0"),
            Ok(Datagram::Reject)
        );
    }

    #[test]
    fn other_datagrams_are_protocol_errors() {
        for bad in [
            &b""[..],
            b"\xff\xff\xff",
            b"\xff\xff\xff\xff",
            b"\xff\xff\xff\xffchallenge rcon \n",
            b"\xff\xff\xff\xffchallenge rcon x\n",
            b"\xff\xff\xff\xffchallenge rcon 99999999999\n",
            b"\xff\xff\xff\xffchallenge rcon +1\n",
            b"\xff\xff\xff\xffchallenge rcon -1\n",
            b"\xff\xff\xff\xffchallenge other 1\n",
            b"\xfe\xff\xff\xfflhi",
            b"lhello",
        ] {
            assert_eq!(parse(bad), Err(Error::Protocol), "{bad:?}");
        }
    }

    #[test]
    fn command_bytes() {
        assert_eq!(
            command(42, b"secret", b"status"),
            b"\xff\xff\xff\xffrcon 42 \"secret\" status"
        );
    }

    #[test]
    fn command_fits_counts_the_longest_challenge() {
        // 4 header + "rcon " + 10 digits + ' ' + '"' + password + '"' + ' ' + command <= 514
        let room = 514 - (4 + 5 + 10 + 1 + 1 + 6 + 1 + 1);
        assert!(command_fits(b"secret", &vec![b'a'; room]));
        assert!(!command_fits(b"secret", &vec![b'a'; room + 1]));
    }
}
