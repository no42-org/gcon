/*
 * Copyright 2026 Ronny Trommer <ronny@no42.org>
 * SPDX-License-Identifier: MIT
 */

//! What proves the password to the server, in each `PasswordForm`.

use crate::quake::dialect::{Dialect, PasswordForm};
use crate::quake::sha1::sha1;
use crate::{Error, text};

/// The password as the game's bytes, for a request that carries `command`.
/// `Invalid` if the form cannot carry the command, `Auth` if the password is empty,
/// `Invalid` if the form cannot carry the password. Checked in that order.
///
/// A plain password is a word on the request line, so only one the server reads
/// back unchanged is taken, because a changed one would be rejected. The server
/// splits its arguments at whitespace and quotes and ends one at `//` or `/*`.
/// ioquake3 turns bytes above 127 into `.` while reading the packet, and `%` where
/// the dialect says so. It carries every command.
///
/// A hashed password is never on the line, so every password of characters up to
/// U+00FF is taken, as Latin-1. One the server does not hold is a wrong password there.
/// A command the server would hash differently is refused: the server answers a
/// digest that does not match like a wrong password.
pub(crate) fn encode(d: &Dialect, password: &str, command: &[u8]) -> Result<Vec<u8>, Error> {
    match d.password_form {
        PasswordForm::Plain => {
            if password.is_empty() {
                return Err(Error::Auth);
            }
            let kept =
                |c: char| c.is_ascii_graphic() && c != '"' && !(c == '%' && d.rewrites_percent);
            if !password.chars().all(kept) || password.contains("//") || password.contains("/*") {
                return Err(Error::Invalid("password cannot be sent to this game"));
            }
            Ok(password.as_bytes().to_vec())
        }
        PasswordForm::MvdsvDigest => {
            if !mvdsv_hashes(command) {
                return Err(Error::Invalid(
                    "command cannot be sent with a hashed password",
                ));
            }
            if password.is_empty() {
                return Err(Error::Auth);
            }
            text::encode(password).ok_or(Error::Invalid(
                "password holds a character the game cannot take",
            ))
        }
    }
}

/// The word between `rcon` and the command on the request line.
/// `password` is what `encode` returned. `unix_time` is the sender's clock in
/// seconds since 1970. Only a form that carries a time stamp reads it, and the
/// length of the word does not depend on it.
pub(crate) fn word(d: &Dialect, password: &[u8], command: &[u8], unix_time: u64) -> Vec<u8> {
    match d.password_form {
        PasswordForm::Plain => password.to_vec(),
        PasswordForm::MvdsvDigest => {
            let time = upper_hex(&unix_time.to_le_bytes());
            let mut hashed: Vec<&[u8]> = vec![b"rcon ", password, &time, b" "];
            // The server hashes the words it parsed, each followed by one space.
            for word in words(command) {
                hashed.extend([word, b" "]);
            }
            let digest = upper_hex(&sha1(&hashed));
            [digest, time].concat()
        }
    }
}

/// Whether MVDSV hashes `command` as the words `words` gives.
/// Its parser reads a word that starts with `"` up to the next quote and drops the
/// line from a word that starts with `//`. It keeps 80 arguments, two of them `rcon`
/// and the digest, and hashes none after those. MVDSV 1.11 also refused every
/// command with byte 0xFF.
fn mvdsv_hashes(command: &[u8]) -> bool {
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
