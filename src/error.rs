/*
 * Copyright 2026 Ronny Trommer <ronny@no42.org>
 * SPDX-License-Identifier: MIT
 */

use std::fmt;
use std::io::ErrorKind;

/// Why a gcon call failed.
#[derive(Debug, Clone, PartialEq, Eq)]
#[non_exhaustive]
pub enum Error {
    /// No reply, or no complete reply, within the deadline. Also an unreachable or stopped server.
    /// The command may still have run.
    Timeout,
    /// The server rejected the password, has none set, or the client has no password.
    Auth,
    /// A reply arrived that cannot be decoded.
    Protocol,
    /// The local operating system refused a socket operation.
    Io(ErrorKind),
    /// The input cannot be sent to this game. Nothing was sent.
    /// The text says why and never holds the password.
    Invalid(&'static str),
}

impl fmt::Display for Error {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Error::Timeout => f.write_str("no reply from the server in time"),
            Error::Auth => f.write_str("authentication failed"),
            Error::Protocol => f.write_str("the server sent a reply that cannot be decoded"),
            Error::Io(kind) => write!(f, "socket error: {kind}"),
            Error::Invalid(why) => write!(f, "invalid input: {why}"),
        }
    }
}

impl std::error::Error for Error {}

impl From<std::io::Error> for Error {
    /// Refused, reset and unreachable mean no server answered, so they map to `Timeout`.
    fn from(err: std::io::Error) -> Self {
        match err.kind() {
            ErrorKind::ConnectionRefused
            | ErrorKind::ConnectionReset
            | ErrorKind::HostUnreachable
            | ErrorKind::NetworkUnreachable => Error::Timeout,
            kind => Error::Io(kind),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn refused_reset_and_unreachable_are_timeouts() {
        use std::io::ErrorKind::*;
        for kind in [
            ConnectionRefused,
            ConnectionReset,
            HostUnreachable,
            NetworkUnreachable,
        ] {
            assert_eq!(Error::from(std::io::Error::from(kind)), Error::Timeout);
        }
    }

    #[test]
    fn other_os_errors_keep_their_kind() {
        assert_eq!(
            Error::from(std::io::Error::from(std::io::ErrorKind::AddrInUse)),
            Error::Io(std::io::ErrorKind::AddrInUse)
        );
    }
}
