/*
 * Copyright 2026 Ronny Trommer <ronny@no42.org>
 * SPDX-License-Identifier: MIT
 */

//! The answer to the `players` command.

use crate::Error;
use crate::status::{Player, Status};

/// What the server appends to the name of a player in the lobby.
const LOBBY: &str = " (Lobby)";

/// Reads the answer to `players`.
/// Only the names and pings are filled. A ping of `-1` is not known.
/// `Error::Protocol` if the first line, the line of dashes or the footer
/// `(N players in total)` is missing, or a row cannot be read.
/// The last line is the only footer, whatever a player is called.
pub(crate) fn parse(text: &str) -> Result<Status, Error> {
    let mut lines: Vec<&str> = text.lines().collect();
    while lines.last().is_some_and(|line| line.is_empty()) {
        lines.pop();
    }
    let [first, _, dashes, rows @ .., footer] = lines.as_slice() else {
        return Err(Error::Protocol);
    };
    if *first != "Players on server:" || dashes.is_empty() || !dashes.chars().all(|c| c == '-') {
        return Err(Error::Protocol);
    }
    if !is_footer(footer) {
        return Err(Error::Protocol);
    }
    let players = rows
        .iter()
        .map(|row| player(row))
        .collect::<Result<_, _>>()?;
    Ok(Status {
        players,
        ..Status::default()
    })
}

/// Whether `line` is `(N players in total)` with a number for `N`.
fn is_footer(line: &str) -> bool {
    line.strip_prefix('(')
        .and_then(|rest| rest.strip_suffix(" players in total)"))
        .is_some_and(|n| !n.is_empty() && n.bytes().all(|b| b.is_ascii_digit()))
}

/// One row: number, address, ping, GUID, then a name that is not empty.
fn player(row: &str) -> Result<Player, Error> {
    let (number, rest) = column(row);
    let (_address, rest) = column(rest);
    let (ping, rest) = column(rest);
    let (_guid, name) = column(rest);
    // An empty name covers a missing GUID: `column` leaves no name behind an empty column.
    if number.parse::<u32>().is_err() || name.is_empty() {
        return Err(Error::Protocol);
    }
    let ping: i32 = ping.parse().map_err(|_| Error::Protocol)?;
    let name = name.strip_suffix(LOBBY).unwrap_or(name);
    Ok(Player {
        name: name.to_string(),
        score: None,
        ping: u32::try_from(ping).ok(),
    })
}

/// The text up to the first space, and what follows the spaces after it.
fn column(text: &str) -> (&str, &str) {
    let (head, tail) = text.split_once(' ').unwrap_or((text, ""));
    (head, tail.trim_start_matches(' '))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::battleye::fixtures::{PLAYERS, PLAYERS_EMPTY};

    fn names_and_pings(status: &Status) -> Vec<(&str, Option<u32>)> {
        status
            .players
            .iter()
            .map(|p| (p.name.as_str(), p.ping))
            .collect()
    }

    #[test]
    fn reads_every_row_of_the_fixture() {
        let status = parse(PLAYERS).unwrap();
        assert_eq!(status.name, None);
        assert_eq!(status.map, None);
        assert_eq!(status.max_players, None);
        assert!(status.vars.is_empty());
        assert_eq!(
            names_and_pings(&status),
            [
                ("Bravo17", Some(63)),
                ("[TRP] jean michelle", Some(0)),
                ("bob", Some(47)),
                ("Max", None),
                ("babasss", None),
                ("(3 players in total)", Some(12)),
            ]
        );
        assert!(status.players.iter().all(|p| p.score.is_none()));
    }

    #[test]
    fn an_empty_server_has_no_players() {
        assert!(parse(PLAYERS_EMPTY).unwrap().players.is_empty());
    }

    #[test]
    fn keeps_inner_spaces_of_a_name() {
        let text = PLAYERS_EMPTY.replace("(0 players", "0   1.2.3.4:2304   5   - a  b\n(1 players");
        assert_eq!(names_and_pings(&parse(&text).unwrap()), [("a  b", Some(5))]);
    }

    #[test]
    fn takes_carriage_returns_as_line_ends() {
        let crlf = PLAYERS.replace('\n', "\r\n");
        assert_eq!(parse(&crlf), parse(PLAYERS));
    }

    #[test]
    fn ignores_line_ends_after_the_footer() {
        for tail in ["\n", "\r\n", "\n\n", "\n\r\n"] {
            let status = parse(&format!("{PLAYERS}{tail}")).unwrap();
            assert_eq!(status.players.len(), 6, "{tail:?}");
        }
    }

    #[test]
    fn refuses_other_text() {
        let lines: Vec<&str> = PLAYERS.lines().collect();
        let without = |i: usize| {
            let mut l = lines.clone();
            l.remove(i);
            l.join("\n")
        };
        let row = |row: &str| PLAYERS_EMPTY.replace("(0 players", &format!("{row}\n(1 players"));
        let cases = [
            String::new(),
            "Unknown command".to_string(),
            "Disallowed command".to_string(),
            without(0),
            without(2),
            lines[..3].join("\n"),
            lines[..lines.len() - 1].join("\n"),
            PLAYERS.replace("(6 players", "(x players"),
            PLAYERS.replace("(6 players", "( players"),
            PLAYERS.replace("Players on server:", "Other:"),
            PLAYERS.replace(&"-".repeat(50), ""),
            row("0   1.2.3.4:2304   5"),
            row("0   1.2.3.4:2304   5   -"),
            row("0   1.2.3.4:2304   5   -   "),
            row("x   1.2.3.4:2304   5   - bob"),
            row("0   1.2.3.4:2304   abc   - bob"),
        ];
        for case in cases {
            assert_eq!(parse(&case), Err(Error::Protocol), "{case:?}");
        }
    }
}
