/*
 * Copyright 2026 Ronny Trommer <ronny@no42.org>
 * SPDX-License-Identifier: MIT
 */

use crate::error::Error;
use crate::quake::dialect::{Dialect, PlayerLine};
use crate::status::{Player, Status};
use crate::text;

/// Parses a status reply payload (the datagram without its header).
/// The first line is the info string, one line per player follows. Blank lines are skipped.
/// `Error::Protocol` if there is no info string or a player line is malformed.
pub(crate) fn parse(d: &Dialect, payload: &[u8]) -> Result<Status, Error> {
    let text = text::decode(payload);
    let mut lines = text.lines();
    let info = lines
        .next()
        .and_then(|l| l.strip_prefix('\\'))
        .ok_or(Error::Protocol)?;

    let mut status = Status::default();
    let tokens: Vec<&str> = info.split('\\').collect();
    // An empty key comes from a trailing backslash and names nothing.
    for pair in tokens.chunks(2).filter(|pair| !pair[0].is_empty()) {
        let value = pair.get(1).copied().unwrap_or("");
        status.vars.insert(pair[0].to_owned(), value.to_owned());
    }
    status.name = status.vars.get(d.name_key).cloned();
    status.map = status.vars.get(d.map_key).cloned();
    status.max_players = status
        .vars
        .get(d.max_players_key)
        .and_then(|v| v.parse().ok());

    // A blank line carries no player, so it must not fail the whole reply.
    for line in lines.filter(|line| !line.is_empty()) {
        status.players.push(parse_player(&d.player_line, line)?);
    }
    Ok(status)
}

fn parse_player(format: &PlayerLine, line: &str) -> Result<Player, Error> {
    let (score, ping, name) = match format {
        PlayerLine::ScorePingName => {
            let mut f = line.splitn(3, ' ');
            (f.next(), f.next(), f.next().and_then(quoted_to_last))
        }
        PlayerLine::QuakeWorld => {
            // userid, frags, time, ping, then the quoted name and the rest.
            let mut f = line.splitn(5, ' ');
            let (_userid, score) = (f.next(), f.next());
            let (_time, ping) = (f.next(), f.next());
            (score, ping, f.next().and_then(quoted_to_next))
        }
    };
    match (score, ping, name) {
        (Some(score), Some(ping), Some(name)) => Ok(Player {
            name: name.to_owned(),
            score: Some(score.parse().map_err(|_| Error::Protocol)?),
            ping: Some(ping.parse().map_err(|_| Error::Protocol)?),
        }),
        _ => Err(Error::Protocol),
    }
}

/// The text from the first double quote to the last one.
/// Names may hold quotes themselves.
fn quoted_to_last(s: &str) -> Option<&str> {
    let (first, last) = (s.find('"')?, s.rfind('"')?);
    (first < last).then(|| &s[first + 1..last])
}

/// The text from the first double quote to the next one.
fn quoted_to_next(s: &str) -> Option<&str> {
    let rest = s.strip_prefix('"')?;
    rest.split_once('"').map(|(name, _)| name)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::quake::dialect::{QUAKE2, QUAKE3, QUAKEWORLD};
    use crate::quake::packet::payload;

    #[test]
    fn quake3_status() {
        let s = parse(&QUAKE3, b"\\sv_hostname\\LAN ^11\\mapname\\q3dm17\\sv_maxclients\\8\\g_gametype\\0\n12 48 \"^1Sarge\"\n-3 0 \"Bot\"\n").unwrap();
        assert_eq!(s.name.as_deref(), Some("LAN ^11"));
        assert_eq!(s.map.as_deref(), Some("q3dm17"));
        assert_eq!(s.max_players, Some(8));
        assert_eq!(s.vars["g_gametype"], "0");
        assert_eq!(
            s.players,
            vec![
                Player {
                    name: "^1Sarge".into(),
                    score: Some(12),
                    ping: Some(48)
                },
                Player {
                    name: "Bot".into(),
                    score: Some(-3),
                    ping: Some(0)
                },
            ]
        );
    }

    #[test]
    fn quakeworld_status() {
        let s = parse(
            &QUAKEWORLD,
            b"\\hostname\\qw\\map\\dm4\\maxclients\\8\n17 5 3 25 \"player\" \"base\" 4 4\n",
        )
        .unwrap();
        assert_eq!(s.map.as_deref(), Some("dm4"));
        assert_eq!(
            s.players,
            vec![Player {
                name: "player".into(),
                score: Some(5),
                ping: Some(25)
            }]
        );
    }

    #[test]
    fn quake2_keys() {
        let s = parse(&QUAKE2, b"\\hostname\\q2\\mapname\\q2dm1\\maxclients\\16\n").unwrap();
        assert_eq!((s.name.as_deref(), s.max_players), (Some("q2"), Some(16)));
    }

    #[test]
    fn empty_server_and_missing_keys() {
        let s = parse(&QUAKE3, b"\\mapname\\q3dm1\n").unwrap();
        assert!(s.players.is_empty());
        assert_eq!((s.name, s.max_players), (None, None));
    }

    #[test]
    fn odd_names() {
        let s = parse(&QUAKE3, b"\\mapname\\q3dm1\n1 2 \"a \"b\" c\"\n3 4 \"back\\slash\"\n5 6 \"\"\n7 8 \"J\xf6rg\"\n").unwrap();
        let names: Vec<_> = s.players.iter().map(|p| p.name.as_str()).collect();
        assert_eq!(names, ["a \"b\" c", "back\\slash", "", "J\u{f6}rg"]);
    }

    #[test]
    fn empty_value_in_info_string() {
        let s = parse(&QUAKE3, b"\\sv_hostname\\\\mapname\\q3dm1\n").unwrap();
        assert_eq!(
            (s.name.as_deref(), s.map.as_deref()),
            (Some(""), Some("q3dm1"))
        );
    }

    #[test]
    fn non_numeric_limit_is_absent() {
        assert_eq!(
            parse(&QUAKE3, b"\\sv_maxclients\\many\n")
                .unwrap()
                .max_players,
            None
        );
    }

    #[test]
    fn blank_lines_and_empty_keys_are_skipped() {
        let s = parse(&QUAKE3, b"\\mapname\\q3dm1\\\n\n1 2 \"n\"\n\n").unwrap();
        assert_eq!(s.vars.keys().collect::<Vec<_>>(), ["mapname"]);
        assert_eq!(s.players.len(), 1);
    }

    /// Whole datagrams, so the header and trailing NUL handling is part of the check.
    #[test]
    fn hostile_payloads_give_ok_or_protocol() {
        // (dialect, payload after the header, players on success or `None` for `Protocol`)
        let rows: [(&Dialect, &[u8], Option<usize>); 18] = [
            (&QUAKE3, b"\\mapname\\a\n1 2 \"\n", None),
            (&QUAKE3, b"\\mapname\\a\n1 2 name\n", None),
            (&QUAKE3, b"\\mapname\\a\n1  2 \"n\"\n", None),
            (&QUAKE3, b"\\mapname\\a\r\n1 2 \"n\"\r\n", Some(1)),
            (&QUAKE3, b"\\mapname\\a\n1 2 \"n\"\n\0", Some(1)),
            (&QUAKE3, b"\\mapname\\a\n1 2 \"n\"\n\n", Some(1)),
            (&QUAKE3, b"\\mapname\\a\nx 2 \"n\"\n", None),
            (&QUAKE3, b"\\mapname\\a\n1 -2 \"n\"\n", None),
            (&QUAKE3, b"\\mapname\\a\n\0\0", None),
            (&QUAKEWORLD, b"\\map\\a\n1 2 3 4 \"\n", None),
            (&QUAKEWORLD, b"\\map\\a\n1 2 3 4 name base 0 0\n", None),
            (&QUAKEWORLD, b"\\map\\a\n1 2  3 4 \"n\" \"s\" 0 0\n", None),
            (
                &QUAKEWORLD,
                b"\\map\\a\r\n1 2 3 4 \"n\" \"s\" 0 0\r\n",
                Some(1),
            ),
            (
                &QUAKEWORLD,
                b"\\map\\a\n1 2 3 4 \"n\" \"s\" 0 0\n\0",
                Some(1),
            ),
            (
                &QUAKEWORLD,
                b"\\map\\a\n1 2 3 4 \"n\" \"s\" 0 0\n\n",
                Some(1),
            ),
            (&QUAKEWORLD, b"\\map\\a\n1 x 3 4 \"n\" \"s\" 0 0\n", None),
            (
                &QUAKEWORLD,
                b"\\map\\a\n1 2 3 4 \"a b\" \"s\" 0 0\n",
                Some(1),
            ),
            (&QUAKEWORLD, b"\\map\\a\n1 2 3 4 \"n\n", None),
        ];
        for (d, rest, expected) in rows {
            let datagram = [d.status_header, rest].concat();
            let result = payload(d.status_header, &datagram).and_then(|p| parse(d, p));
            assert_eq!(
                result.map(|s| s.players.len()),
                expected.ok_or(Error::Protocol),
                "{:?}",
                text::decode(rest)
            );
        }
    }

    #[test]
    fn quakeworld_name_may_hold_a_space() {
        let s = parse(&QUAKEWORLD, b"\\map\\a\n1 2 3 4 \"a b\" \"s\" 0 0\n").unwrap();
        assert_eq!(s.players[0].name, "a b");
    }

    #[test]
    fn malformed_replies() {
        for bad in [
            &b""[..],
            b"no info line",
            b"\\mapname\\q3dm1\nnot a player\n",
            b"\\mapname\\q3dm1\n1 x \"n\"\n",
        ] {
            assert_eq!(parse(&QUAKE3, bad), Err(Error::Protocol));
        }
    }
}
