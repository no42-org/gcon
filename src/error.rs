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
    /// A GoldSrc server also gives it for a banned address, an address without
    /// the RCON privilege, and the ban notice in answer to a status query.
    /// A Source server gives it when it closes the connection right after the password,
    /// as it does for a banned address, and for its ban notice in answer to a status query.
    Auth,
    /// A reply arrived that cannot be decoded or was not expected.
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

/// `EHOSTDOWN`, reported when a host on the LAN is down. Rust gives it no
/// `ErrorKind` of its own, so it is matched by its number, which differs per OS.
#[cfg(any(target_os = "linux", target_os = "android"))]
const EHOSTDOWN: i32 = 112;
#[cfg(all(unix, not(any(target_os = "linux", target_os = "android"))))]
const EHOSTDOWN: i32 = 64;

impl From<std::io::Error> for Error {
    /// Refused, reset, unreachable, down and timed out mean no server answered, so they map to `Timeout`.
    fn from(err: std::io::Error) -> Self {
        #[cfg(unix)]
        if err.raw_os_error() == Some(EHOSTDOWN) {
            return Error::Timeout;
        }
        match err.kind() {
            ErrorKind::ConnectionRefused
            | ErrorKind::ConnectionReset
            | ErrorKind::ConnectionAborted
            | ErrorKind::BrokenPipe
            | ErrorKind::HostUnreachable
            | ErrorKind::NetworkUnreachable
            | ErrorKind::NetworkDown
            | ErrorKind::TimedOut => Error::Timeout,
            kind => Error::Io(kind),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn refused_reset_closed_unreachable_and_timed_out_are_timeouts() {
        use std::io::ErrorKind::*;
        for kind in [
            ConnectionRefused,
            ConnectionReset,
            ConnectionAborted,
            BrokenPipe,
            HostUnreachable,
            NetworkUnreachable,
            NetworkDown,
            TimedOut,
        ] {
            assert_eq!(Error::from(std::io::Error::from(kind)), Error::Timeout);
        }
    }

    #[cfg(unix)]
    #[test]
    fn host_down_is_a_timeout() {
        assert_eq!(
            Error::from(std::io::Error::from_raw_os_error(EHOSTDOWN)),
            Error::Timeout
        );
    }

    #[test]
    fn other_os_errors_keep_their_kind() {
        assert_eq!(
            Error::from(std::io::Error::from(std::io::ErrorKind::AddrInUse)),
            Error::Io(std::io::ErrorKind::AddrInUse)
        );
    }
}
