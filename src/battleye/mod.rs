/*
 * Copyright 2026 Ronny Trommer <ronny@no42.org>
 * SPDX-License-Identifier: MIT
 */

#[cfg(test)]
pub(crate) mod fixtures;
pub(crate) mod packet;
pub(crate) mod players;
pub(crate) mod session;

use crate::Error;
use crate::protocol::Request;
use packet::{MAX_COMMAND, MAX_PASSWORD};

/// Checks the command, then the password, and returns the command as bytes. Sends nothing.
/// The request holds no password, because the session sends it at login.
/// `Error::Invalid` for a command that is empty, is above 1391 bytes or holds a
/// control character. The server reads an empty command as a keep-alive.
/// `Error::Auth` for an empty password.
/// `Error::Invalid` for a password above 32 bytes or with a control character.
pub(crate) fn request(password: &str, command: &str) -> Result<Request, Error> {
    if command.is_empty() {
        return Err(Error::Invalid("command is empty"));
    }
    if command.len() > MAX_COMMAND {
        return Err(Error::Invalid("command too long"));
    }
    if command.contains(char::is_control) {
        return Err(Error::Invalid("command holds a control character"));
    }
    if password.is_empty() {
        return Err(Error::Auth);
    }
    if !password_fits(password) {
        return Err(Error::Invalid("password cannot be sent to this game"));
    }
    Ok(Request {
        // The session sends the password at login.
        #[cfg(any(feature = "quake", feature = "goldsrc", feature = "source"))]
        password: Vec::new(),
        command: command.as_bytes().to_vec(),
    })
}

/// Whether the server can take `password`: 1 to 32 bytes without a control character.
pub(crate) fn password_fits(password: &str) -> bool {
    !password.is_empty() && password.len() <= MAX_PASSWORD && !password.contains(char::is_control)
}

/// `value` unchanged, or `Error::Invalid`.
/// BattlEye commands have no quoting. An empty value, whitespace, a control
/// character, `"` or `;` would split the command.
pub(crate) fn quote(value: &str) -> Result<String, Error> {
    if value.is_empty()
        || value.contains(|c: char| c.is_whitespace() || c.is_control() || c == '"' || c == ';')
    {
        return Err(Error::Invalid("value cannot be quoted for this game"));
    }
    Ok(value.to_string())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn is_invalid<T>(result: Result<T, Error>) -> bool {
        matches!(result, Err(Error::Invalid(_)))
    }

    #[test]
    fn request_carries_the_command() {
        let request = request("secret", "say -1 hi").unwrap();
        assert_eq!(request.command, b"say -1 hi");
    }

    #[test]
    fn request_takes_the_limits() {
        assert!(request("pw", &"a".repeat(1391)).is_ok());
        assert!(request(&"p".repeat(32), "players").is_ok());
        assert!(request("pw", "gr\u{fc}\u{df}e").is_ok());
    }

    #[test]
    fn request_refuses_what_the_server_cannot_take() {
        assert!(is_invalid(request("pw", "")));
        assert!(is_invalid(request("pw", &"a".repeat(1392))));
        assert!(is_invalid(request("pw", "a\nb")));
        assert!(is_invalid(request("pw", "a\0b")));
        assert!(is_invalid(request(&"p".repeat(33), "players")));
        assert!(is_invalid(request("a\nb", "players")));
        assert!(matches!(request("", "players"), Err(Error::Auth)));
    }

    #[test]
    fn request_checks_the_command_first() {
        assert!(is_invalid(request("", "")));
    }

    #[test]
    fn the_invalid_text_never_holds_the_password() {
        let password = format!("p4ss{}", "x".repeat(29));
        let Err(Error::Invalid(text)) = request(&password, "players") else {
            panic!("expected Invalid");
        };
        assert!(!text.contains("p4ss"));
    }

    #[test]
    fn quote_passes_a_plain_value() {
        assert_eq!(quote("3"), Ok("3".to_string()));
        assert_eq!(quote("Bravo17"), Ok("Bravo17".to_string()));
    }

    #[test]
    fn quote_refuses_what_would_split_the_command() {
        for value in ["", "a b", "a\tb", "a\nb", "a\0b", "a\"b", "a;b"] {
            assert!(is_invalid(quote(value)), "{value:?}");
        }
    }
}
