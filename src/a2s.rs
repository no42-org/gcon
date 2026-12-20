/*
 * Copyright 2026 Ronny Trommer <ronny@no42.org>
 * SPDX-License-Identifier: MIT
 */

#[cfg(test)]
pub(crate) mod fixtures;

use crate::error::Error;
use crate::net::Socket;
use crate::reply;
use crate::status::{Player, Status};
use crate::text::decode_utf8;
use std::time::Duration;
use tokio::time::Instant;

/// The 4 bytes a server sends to ask the client to repeat a request with them.
pub(crate) type Challenge = [u8; 4];

const HEADER: [u8; 4] = [0xff; 4];

/// The A2S_INFO request. `None` is the first request.
/// Pass the challenge the server sent when it asked for one.
pub(crate) fn info_request(challenge: Option<Challenge>) -> Vec<u8> {
    let mut out = [&HEADER[..], b"TSource Engine Query\0"].concat();
    out.extend(challenge.into_iter().flatten());
    out
}

/// The A2S_PLAYER request. `None` asks the server for a challenge.
/// The header bytes stand in for the challenge because the protocol defines
/// `FF FF FF FF` in that place as "send me a challenge".
pub(crate) fn players_request(challenge: Option<Challenge>) -> Vec<u8> {
    let mut out = [&HEADER[..], b"U"].concat();
    out.extend(challenge.unwrap_or(HEADER));
    out
}

/// What the server says about itself in answer to an info request.
#[derive(Debug, PartialEq)]
pub(crate) struct Info {
    pub name: String,
    pub map: String,
    pub max_players: u32,
}

#[derive(Debug, PartialEq)]
pub(crate) enum Answer {
    Challenge(Challenge),
    Info(Info),
    Players(Vec<Player>),
    /// Console text in place of an answer, such as the ban notice.
    Print,
}

/// A whole datagram from the server on a query socket.
/// `Error::Protocol` if it is none of the above.
/// Never panics, whatever the bytes.
pub(crate) fn parse(datagram: &[u8]) -> Result<Answer, Error> {
    let body = datagram.strip_prefix(&HEADER).ok_or(Error::Protocol)?;
    let (&kind, rest) = body.split_first().ok_or(Error::Protocol)?;
    let mut cur = Cursor(rest);
    let answer = match kind {
        b'A' => cur
            .take(4)
            .and_then(|c| c.try_into().ok())
            .map(Answer::Challenge),
        b'I' => cur.u8().and_then(|_protocol| cur.info(2)),
        b'm' => cur.string().and_then(|_address| cur.info(0)),
        b'D' => cur.players(),
        b'l' => Some(Answer::Print),
        _ => None,
    };
    answer.ok_or(Error::Protocol)
}

/// What a players query that gets no answer means.
/// Each variant exists with the family that uses it.
pub(crate) enum UnansweredPlayers {
    /// The query fails with `Error::Timeout`. GoldSrc.
    #[cfg(feature = "goldsrc")]
    Fails,
    /// The status has an empty player list. Source.
    #[cfg(feature = "source")]
    IsEmpty,
}

/// Runs one status query on `socket`: info, then players, each repeated once with a challenge.
/// `reassemble` joins the family's split datagrams. Ends `wait` after the first send.
/// `unanswered_players` says what a players query without an answer means.
/// Closes the socket on return.
/// `Error::Auth` if the server answers with text, such as the ban notice.
/// `Error::Timeout` if the info answer is missing at the end of `wait`.
/// A missing players answer ends the query at the end of `wait`, as `unanswered_players` says.
/// `Error::Protocol` for an answer that cannot be decoded, or a second, different
/// challenge for one request.
pub(crate) async fn status(
    socket: Socket,
    wait: Duration,
    mut reassemble: impl FnMut(Vec<u8>) -> Result<Option<Vec<u8>>, Error>,
    unanswered_players: UnansweredPlayers,
) -> Result<Status, Error> {
    let by = reply::deadline_at(wait);
    let info = ask(
        &socket,
        by,
        &mut reassemble,
        info_request,
        |answer| match answer {
            Answer::Info(info) => Some(info),
            _ => None,
        },
    )
    .await?
    .ok_or(Error::Timeout)?;
    let players = ask(
        &socket,
        by,
        &mut reassemble,
        players_request,
        |answer| match answer {
            Answer::Players(players) => Some(players),
            _ => None,
        },
    )
    .await?;
    let players = match players {
        Some(players) => players,
        None => match unanswered_players {
            #[cfg(feature = "goldsrc")]
            UnansweredPlayers::Fails => return Err(Error::Timeout),
            #[cfg(feature = "source")]
            UnansweredPlayers::IsEmpty => Vec::new(),
        },
    };
    Ok(Status {
        name: Some(info.name),
        map: Some(info.map),
        max_players: Some(info.max_players),
        players,
        ..Status::default()
    })
}

/// Sends `request(None)` and waits until `by` for the answer that `pick` takes.
/// `None` if it has not arrived by then.
/// Answers the first challenge by sending `request` with it, and skips that same
/// challenge if it comes again. A different second challenge is `Error::Protocol`.
/// Skips answers `pick` refuses: a late answer to the step before.
async fn ask<T>(
    socket: &Socket,
    by: Instant,
    reassemble: &mut impl FnMut(Vec<u8>) -> Result<Option<Vec<u8>>, Error>,
    request: fn(Option<Challenge>) -> Vec<u8>,
    pick: impl Fn(Answer) -> Option<T>,
) -> Result<Option<T>, Error> {
    socket.send(&request(None)).await?;
    let mut answered = None;
    loop {
        let Some(datagram) = reply::recv_by(socket, by).await? else {
            return Ok(None);
        };
        let Some(whole) = reassemble(datagram)? else {
            continue;
        };
        match parse(&whole)? {
            Answer::Challenge(challenge) => match answered {
                None => {
                    answered = Some(challenge);
                    socket.send(&request(Some(challenge))).await?;
                }
                Some(earlier) if earlier == challenge => {}
                Some(_) => return Err(Error::Protocol),
            },
            Answer::Print => return Err(Error::Auth),
            answer => {
                if let Some(picked) = pick(answer) {
                    return Ok(Some(picked));
                }
            }
        }
    }
}

/// Reads from the front of a datagram. Every read returns `None` at the end of the data.
struct Cursor<'a>(&'a [u8]);

impl<'a> Cursor<'a> {
    fn take(&mut self, n: usize) -> Option<&'a [u8]> {
        let (head, tail) = self.0.split_at_checked(n)?;
        self.0 = tail;
        Some(head)
    }

    fn u8(&mut self) -> Option<u8> {
        self.take(1).map(|b| b[0])
    }

    /// A NUL-terminated string, decoded as UTF-8. `None` if there is no NUL.
    fn string(&mut self) -> Option<String> {
        let end = self.0.iter().position(|&b| b == 0)?;
        let text = decode_utf8(&self.0[..end]);
        self.0 = &self.0[end + 1..];
        Some(text)
    }

    /// The fields of an info reply up to the max players.
    /// `app_id_len` is the size of the app id between the game and the player counts.
    fn info(&mut self, app_id_len: usize) -> Option<Answer> {
        let name = self.string()?;
        let map = self.string()?;
        let _folder = self.string()?;
        let _game = self.string()?;
        self.take(app_id_len)?;
        let _players = self.u8()?;
        let max_players = self.u8()?.into();
        Some(Answer::Info(Info {
            name,
            map,
            max_players,
        }))
    }

    /// The players reply. An entry cut off by the end of the data ends the list.
    fn players(&mut self) -> Option<Answer> {
        let count = self.u8()?;
        let mut players = Vec::new();
        for _ in 0..count {
            let Some(player) = self.player() else { break };
            players.push(player);
        }
        Some(Answer::Players(players))
    }

    fn player(&mut self) -> Option<Player> {
        let _index = self.u8()?;
        let name = self.string()?;
        let score = i32::from_le_bytes(self.take(4)?.try_into().ok()?);
        let _duration = self.take(4)?;
        Some(Player {
            name,
            score: Some(score),
            ping: None,
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use fixtures::{info, old};

    const H: &[u8] = b"\xff\xff\xff\xff";
    fn cat(parts: &[&[u8]]) -> Vec<u8> {
        parts.concat()
    }

    #[test]
    fn requests() {
        assert_eq!(
            info_request(None),
            b"\xff\xff\xff\xffTSource Engine Query\0"
        );
        assert_eq!(
            info_request(Some([1, 2, 3, 4])),
            b"\xff\xff\xff\xffTSource Engine Query\0\x01\x02\x03\x04"
        );
        assert_eq!(players_request(None), b"\xff\xff\xff\xffU\xff\xff\xff\xff");
        assert_eq!(
            players_request(Some([1, 2, 3, 4])),
            b"\xff\xff\xff\xffU\x01\x02\x03\x04"
        );
    }

    #[test]
    fn challenge() {
        assert_eq!(
            parse(b"\xff\xff\xff\xffA\x0a\x08\x5e\xea"),
            Ok(Answer::Challenge([0x0a, 0x08, 0x5e, 0xea]))
        );
    }

    #[test]
    fn new_and_old_info() {
        for d in [info(), old()] {
            assert_eq!(
                parse(&d),
                Ok(Answer::Info(Info {
                    name: "LAN Party #1".into(),
                    map: "de_dust2".into(),
                    max_players: 16
                }))
            );
        }
    }

    #[test]
    fn players() {
        assert_eq!(
            parse(&fixtures::players()),
            Ok(Answer::Players(vec![
                Player {
                    name: "Sarge".into(),
                    score: Some(7),
                    ping: None
                },
                Player {
                    name: "J\u{f6}rg".into(),
                    score: Some(-3),
                    ping: None
                },
            ]))
        );
    }

    #[test]
    fn players_edge_cases() {
        // No players.
        assert_eq!(parse(b"\xff\xff\xff\xffD\x00"), Ok(Answer::Players(vec![])));
        // The count says 3, one entry is there: a connecting player has no entry.
        let d = cat(&[
            H,
            b"D\x03",
            b"\x00a\0",
            &1i32.to_le_bytes(),
            &0f32.to_le_bytes(),
        ]);
        assert_eq!(
            parse(&d).map(|a| matches!(a, Answer::Players(p) if p.len() == 1)),
            Ok(true)
        );
        // An empty name and a name that is not UTF-8 are kept.
        let d = cat(&[
            H,
            b"D\x02",
            b"\x00\0",
            &0i32.to_le_bytes(),
            &0f32.to_le_bytes(),
            b"\x01\xff\0",
            &0i32.to_le_bytes(),
            &0f32.to_le_bytes(),
        ]);
        assert_eq!(
            parse(&d).map(|a| matches!(a, Answer::Players(p) if p[0].name.is_empty() && p[1].name == "\u{fffd}")),
            Ok(true)
        );
        // An entry cut off in the middle ends the list at the last whole entry.
        let d = cat(&[
            H,
            b"D\x02",
            b"\x00a\0",
            &1i32.to_le_bytes(),
            &0f32.to_le_bytes(),
            b"\x01b\0\x01",
        ]);
        assert_eq!(
            parse(&d).map(|a| matches!(a, Answer::Players(p) if p.len() == 1)),
            Ok(true)
        );
    }

    #[test]
    fn print() {
        let ban_notice = b"\xff\xff\xff\xfflYou have been banned from this server.\n\0";
        assert_eq!(parse(ban_notice), Ok(Answer::Print));
    }

    #[test]
    fn hostile_datagrams_are_protocol_errors() {
        for bad in [
            &b""[..],
            b"\xff\xff\xff\xff",
            b"\xff\xff\xff\xffA\x01\x02",
            b"\xff\xff\xff\xffI",
            b"\xff\xff\xff\xffI\x30name",
            b"\xff\xff\xff\xffI\x30a\0b\0c\0d\0\x0a\x00\x05",
            b"\xff\xff\xff\xffm",
            b"\xff\xff\xff\xffma\0b\0c\0d\0e\0\x05",
            b"\xff\xff\xff\xffD",
            b"\xff\xff\xff\xffZ",
            b"\xfe\xff\xff\xffD\x00",
        ] {
            assert_eq!(parse(bad), Err(Error::Protocol), "{bad:?}");
        }
    }
}
