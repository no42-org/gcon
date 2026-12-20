/*
 * Copyright 2026 Ronny Trommer <ronny@no42.org>
 * SPDX-License-Identifier: MIT
 */

use crate::error::Error;
use crate::quake::dialect::Dialect;

/// The datagram that runs `command` on the server.
pub(crate) fn command(d: &Dialect, password: &[u8], command: &[u8]) -> Vec<u8> {
    [d.oob, b"rcon ", password, b" ", command].concat()
}

/// Whether the line `rcon <password> <command>` fits the server's line buffer.
/// The server cuts a longer line, so the command would run truncated.
pub(crate) fn command_fits(d: &Dialect, password: &[u8], command: &[u8]) -> bool {
    b"rcon ".len() + password.len() + 1 + command.len() <= d.max_line_len
}

/// The datagram that asks the server for its status.
pub(crate) fn status(d: &Dialect) -> Vec<u8> {
    [d.oob, d.status_request.as_bytes()].concat()
}

/// The datagram without its header and without one trailing NUL byte.
/// `Error::Protocol` if the header does not match.
pub(crate) fn payload<'a>(header: &[u8], datagram: &'a [u8]) -> Result<&'a [u8], Error> {
    let payload = datagram.strip_prefix(header).ok_or(Error::Protocol)?;
    // QuakeWorld sends the C string with its terminator (`QW/server/sv_send.c`,
    // `strlen(send)+1`). No reply text holds a NUL, so dropping one is safe for every dialect.
    Ok(payload.strip_suffix(b"\0").unwrap_or(payload))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::quake::dialect::{MOHAA, QUAKE3, QUAKEWORLD};

    #[test]
    fn command_request_bytes() {
        assert_eq!(
            command(&QUAKE3, b"secret", b"map q3dm17"),
            b"\xff\xff\xff\xffrcon secret map q3dm17"
        );
        assert_eq!(
            command(&MOHAA, b"secret", b"status"),
            b"\xff\xff\xff\xff\x02rcon secret status"
        );
    }

    #[test]
    fn status_request_bytes() {
        assert_eq!(status(&QUAKE3), b"\xff\xff\xff\xffgetstatus");
        assert_eq!(status(&QUAKEWORLD), b"\xff\xff\xff\xffstatus");
    }

    #[test]
    fn payload_strips_the_header() {
        assert_eq!(
            payload(QUAKE3.reply_header, b"\xff\xff\xff\xffprint\nhello\n"),
            Ok(&b"hello\n"[..])
        );
        assert_eq!(
            payload(QUAKEWORLD.reply_header, b"\xff\xff\xff\xffnhello\n"),
            Ok(&b"hello\n"[..])
        );
        assert_eq!(
            payload(QUAKE3.reply_header, b"\xff\xff\xff\xffprint\n"),
            Ok(&b""[..])
        );
    }

    #[test]
    fn payload_drops_one_trailing_nul() {
        assert_eq!(
            payload(QUAKEWORLD.reply_header, b"\xff\xff\xff\xffnhello\n\0"),
            Ok(&b"hello\n"[..])
        );
        assert_eq!(
            payload(QUAKE3.reply_header, b"\xff\xff\xff\xffprint\n\0"),
            Ok(&b""[..])
        );
        assert_eq!(
            payload(QUAKE3.reply_header, b"\xff\xff\xff\xffprint\na\0\0"),
            Ok(&b"a\0"[..])
        );
    }

    #[test]
    fn payload_rejects_other_datagrams() {
        for bad in [
            &b""[..],
            b"\xff\xff\xff",
            b"\xff\xff\xff\xffdisconnect",
            b"print\nhello",
        ] {
            assert_eq!(payload(QUAKE3.reply_header, bad), Err(Error::Protocol));
        }
    }
}
