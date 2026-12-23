/*
 * Copyright 2026 Ronny Trommer <ronny@no42.org>
 * SPDX-License-Identifier: MIT
 */

use crate::error::Error;
use crate::quake::dialect::{Dialect, PasswordForm};
use crate::quake::sha1::sha1;

/// The datagram that runs `command` on the server.
/// `unix_time` is the sender's clock in seconds since 1970. Only a password form
/// that carries a time stamp reads it.
pub(crate) fn command(d: &Dialect, password: &[u8], command: &[u8], unix_time: u64) -> Vec<u8> {
    let credential = match d.password_form {
        PasswordForm::Plain => password.to_vec(),
        PasswordForm::MvdsvDigest => mvdsv_credential(password, command, unix_time),
    };
    [d.oob, b"rcon ", &credential, b" ", command].concat()
}

/// The length of MVDSV's digest and time stamp, in hex digits.
const MVDSV_CREDENTIAL_LEN: usize = 40 + 16;

/// `<digest><time>` as `PasswordForm::MvdsvDigest` describes them.
fn mvdsv_credential(password: &[u8], command: &[u8], unix_time: u64) -> Vec<u8> {
    let time = upper_hex(&unix_time.to_le_bytes());
    let mut hashed: Vec<&[u8]> = vec![b"rcon ", password, &time, b" "];
    // The server hashes the words it parsed, each followed by one space.
    for word in words(command) {
        hashed.extend([word, b" "]);
    }
    let digest = upper_hex(&sha1(&hashed));
    [digest, time].concat()
}

/// Whether MVDSV hashes `command` as the words `words` gives.
/// Its parser reads a word that starts with `"` up to the next quote and drops the
/// line from a word that starts with `//`. It keeps 80 arguments, two of them `rcon`
/// and the digest, and hashes none after those. MVDSV 1.11 also refused every
/// command with byte 0xFF.
pub(crate) fn mvdsv_hashes(command: &[u8]) -> bool {
    !command.contains(&0xFF)
        && words(command).count() <= 78
        && !words(command).any(|word| word.starts_with(b"\"") || word.starts_with(b"//"))
}

/// The command split at spaces.
fn words(command: &[u8]) -> impl Iterator<Item = &[u8]> {
    command
        .split(|&b| b == b' ')
        .filter(|word| !word.is_empty())
}

/// Each byte as two upper-case hex digits. MVDSV refuses a lower-case digest.
fn upper_hex(bytes: &[u8]) -> Vec<u8> {
    bytes
        .iter()
        .flat_map(|byte| [byte >> 4, byte & 0xF])
        .map(|nibble| b"0123456789ABCDEF"[usize::from(nibble)])
        .collect()
}

/// Whether the request line for `command` fits the server's line buffer.
/// The server cuts a longer line, so the command would run truncated.
pub(crate) fn command_fits(d: &Dialect, password: &[u8], command: &[u8]) -> bool {
    let credential_len = match d.password_form {
        PasswordForm::Plain => password.len(),
        PasswordForm::MvdsvDigest => MVDSV_CREDENTIAL_LEN,
    };
    b"rcon ".len() + credential_len + 1 + command.len() <= d.max_line_len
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
    use crate::quake::dialect::{MOHAA, MVDSV, QUAKE3, QUAKEWORLD};

    #[test]
    fn command_request_bytes() {
        assert_eq!(
            command(&QUAKE3, b"secret", b"map q3dm17", 0),
            b"\xff\xff\xff\xffrcon secret map q3dm17"
        );
        assert_eq!(
            command(&MOHAA, b"secret", b"status", 0),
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

    const AT: u64 = 1_766_400_000;

    #[test]
    fn mvdsv_command_carries_digest_and_time() {
        assert_eq!(
            command(&MVDSV, b"secret", b"status", AT),
            b"\xff\xff\xff\xffrcon D94E264099A4E38E34819DA65019292817B0910C0020496900000000 status"
        );
    }

    #[test]
    fn mvdsv_digest_counts_each_word_once() {
        assert_eq!(
            command(&MVDSV, b"secret", b"say  hi there", AT),
            b"\xff\xff\xff\xffrcon 0186A9C49F626A46F826C369C667D50029CA0DE20020496900000000 say  hi there"
        );
    }

    #[test]
    fn mvdsv_digest_covers_the_games_bytes() {
        assert_eq!(
            command(&MVDSV, b"secret", b"echo J\xf6rg", AT),
            b"\xff\xff\xff\xffrcon ACD627DE70AF41F2D69E11D8F7157BE172FCBB330020496900000000 echo J\xf6rg"
        );
    }

    #[test]
    fn mvdsv_line_length_counts_the_digest() {
        // rcon + space + 56 digits + space = 62 bytes before the command.
        assert!(command_fits(&MVDSV, b"x", &[b'a'; 1023 - 62]));
        assert!(!command_fits(&MVDSV, b"x", &[b'a'; 1023 - 61]));
    }

    #[test]
    fn plain_command_ignores_the_time() {
        assert_eq!(
            command(&QUAKEWORLD, b"secret", b"status", AT),
            b"\xff\xff\xff\xffrcon secret status"
        );
    }

    #[test]
    fn mvdsv_digest_covers_the_whole_password() {
        assert_eq!(
            command(&MVDSV, b"my pass", b"status", AT),
            b"\xff\xff\xff\xffrcon B72ED39C986BD2A58DC55876FDF9B667A8691E280020496900000000 status"
        );
    }
}
