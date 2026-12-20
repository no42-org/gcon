/*
 * Copyright 2026 Ronny Trommer <ronny@no42.org>
 * SPDX-License-Identifier: MIT
 */

pub(crate) mod packet;
pub(crate) mod split;

use crate::Error;
use crate::a2s::{self, Answer, Challenge};
use crate::net::Socket;
use crate::protocol::{Reply, Request};
use crate::reply;
use crate::status::Status;
use crate::text::decode_utf8;
use packet::Datagram;
use split::Reassembler;
use std::ops::ControlFlow;
use std::time::Duration;
use tokio::time::Instant;

/// What a banned address gets in answer to every packet.
const BANNED: &[u8] = b"You have been banned from this server.\n";

/// The command and password as UTF-8, or why they cannot be sent.
/// Checks the command, then the password, then the datagram length.
pub(crate) fn request(password: &str, command: &str) -> Result<Request, Error> {
    // A line break ends the request line and a NUL truncates it.
    if command.contains(char::is_control) {
        return Err(Error::Invalid("command holds a control character"));
    }
    if password.is_empty() {
        return Err(Error::Auth);
    }
    // The password sits in quotes on the request line.
    if password.contains(['"', '\n', '\r', '\0']) {
        return Err(Error::Invalid("password cannot be sent to this game"));
    }
    let (password, command) = (password.as_bytes().to_vec(), command.as_bytes().to_vec());
    if !packet::command_fits(&password, &command) {
        return Err(Error::Invalid("command too long"));
    }
    Ok(Request { password, command })
}

/// Quotes `value` as one console argument.
/// `Error::Invalid` for a quote or a control character, which would end the argument.
pub(crate) fn quote(value: &str) -> Result<String, Error> {
    if value.contains(|c: char| c == '"' || c.is_control()) {
        return Err(Error::Invalid("value cannot be quoted for this game"));
    }
    Ok(format!("\"{value}\""))
}

/// Runs one RCON command on `socket`: asks for a challenge, then sends the command
/// and collects the reply until no datagram arrives for `reply::QUIET`.
/// Closes the socket on return. `deadline` covers both steps, from the first send.
/// `Reply::Refused` without sending the command if the server answers the
/// challenge request with the ban notice.
/// A rejection in the first whole datagram of the reply returns at once,
/// whatever arrives after it. See [`rejection`].
/// `Error::Timeout` if a step gets no answer in time, or the reply runs until the deadline.
/// A repeated challenge reply while the reply arrives is skipped.
/// `Error::Protocol` for a rejected challenge, any other unexpected datagram,
/// or a reply above 1 MiB.
pub(crate) async fn command(
    socket: Socket,
    request: Request,
    deadline: Duration,
) -> Result<Reply, Error> {
    let by = reply::deadline_at(deadline);
    socket.send(packet::CHALLENGE_REQUEST).await?;
    let answer = reply::recv_by(&socket, by).await?.ok_or(Error::Timeout)?;
    let challenge = match packet::parse(&answer)? {
        Datagram::Challenge(challenge) => challenge,
        Datagram::Print(BANNED) => return Ok(Reply::Refused),
        _ => return Err(Error::Protocol),
    };

    socket
        .send(&packet::command(
            challenge,
            &request.password,
            &request.command,
        ))
        .await?;
    let mut split = Reassembler::default();
    let mut first = true;
    let collected = reply::collect(&socket, by, |datagram| {
        let Some(whole) = split.push(datagram)? else {
            return Ok(ControlFlow::Continue(None));
        };
        let text = match packet::parse(&whole)? {
            Datagram::Print(text) => text,
            // A duplicated challenge reply adds no text.
            Datagram::Challenge(_) => return Ok(ControlFlow::Continue(None)),
            Datagram::Reject => return Err(Error::Protocol),
        };
        if std::mem::take(&mut first) {
            if let Some(stated) = rejection(text) {
                return Ok(ControlFlow::Break(stated));
            }
        }
        Ok(ControlFlow::Continue(Some(text.to_vec())))
    })
    .await?;
    Ok(match collected {
        ControlFlow::Break(rejection) => rejection,
        ControlFlow::Continue(bytes) => Reply::Text(decode_utf8(&bytes)),
    })
}

/// The rejection that `first`, the text of the first whole datagram of a command
/// reply, states. `None` for ordinary output.
/// The same words later in the reply, or after other text, are output.
/// Output that itself starts with the line `Bad rcon_password.` reads as a rejection.
fn rejection(first: &[u8]) -> Option<Reply> {
    if first == BANNED {
        return Some(Reply::Refused);
    }
    match first.strip_prefix(b"Bad rcon_password.\n")? {
        b"" => Some(Reply::BadPassword),
        b"No password set for this server.\n" | b"No privilege.\n" | b"Bad challenge.\n" => {
            Some(Reply::Refused)
        }
        // A reason this code does not know. Never send the password again.
        _ => Some(Reply::BadPassword),
    }
}

/// Runs one status query on `socket`: the info request, then the players request.
/// Closes the socket on return. Ends `wait` after the first send.
/// `Error::Auth` if the server answers with text, such as the ban notice.
/// `Error::Timeout` if an answer is missing at the end of `wait`.
/// `Error::Protocol` for an answer that cannot be decoded, or a second, different
/// challenge for one request.
pub(crate) async fn status(socket: Socket, wait: Duration) -> Result<Status, Error> {
    let by = reply::deadline_at(wait);
    let mut split = Reassembler::default();
    let info = ask(
        &socket,
        by,
        &mut split,
        a2s::info_request,
        |answer| match answer {
            Answer::Info(info) => Some(info),
            _ => None,
        },
    )
    .await?;
    let players = ask(
        &socket,
        by,
        &mut split,
        a2s::players_request,
        |answer| match answer {
            Answer::Players(players) => Some(players),
            _ => None,
        },
    )
    .await?;
    Ok(Status {
        name: Some(info.name),
        map: Some(info.map),
        max_players: Some(info.max_players),
        players,
        ..Status::default()
    })
}

/// Sends `request(None)` and waits until `by` for the answer that `pick` takes.
/// Answers the first challenge by sending `request` with it, and skips that same
/// challenge if it comes again. A different second challenge is `Error::Protocol`.
/// Skips answers `pick` refuses: a late answer to the step before.
async fn ask<T>(
    socket: &Socket,
    by: Instant,
    split: &mut Reassembler,
    request: fn(Option<Challenge>) -> Vec<u8>,
    pick: impl Fn(Answer) -> Option<T>,
) -> Result<T, Error> {
    socket.send(&request(None)).await?;
    let mut answered = None;
    loop {
        let datagram = reply::recv_by(socket, by).await?.ok_or(Error::Timeout)?;
        let Some(whole) = split.push(datagram)? else {
            continue;
        };
        match a2s::parse(&whole)? {
            Answer::Challenge(challenge) => match answered {
                None => {
                    answered = Some(challenge);
                    socket.send(&request(Some(challenge))).await?;
                }
                Some(earlier) if earlier == challenge => {}
                Some(_) => return Err(Error::Protocol),
            },
            Answer::Print(_) => return Err(Error::Auth),
            answer => {
                if let Some(picked) = pick(answer) {
                    return Ok(picked);
                }
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::net::fake::{self, FakeServer, fake};
    use packet::CHALLENGE_REQUEST;
    use tokio::task::JoinHandle;
    use tokio::time::{sleep, sleep_until};

    #[test]
    fn request_checks() {
        assert!(request("secret", "status").is_ok());
        assert!(request("lan party {1}", "say \"hi there\"").is_ok());
        assert_eq!(
            request("J\u{f6}rg", "say gr\u{fc}\u{df}e").map(|r| r.command),
            Ok("say gr\u{fc}\u{df}e".as_bytes().to_vec())
        );
        assert_eq!(request("", "status").err(), Some(Error::Auth));
        // The command is checked before the password.
        assert!(matches!(request("", "a\nb"), Err(Error::Invalid(_))));
        for (password, command) in [
            ("a\"b", "status"),
            ("a\nb", "status"),
            ("a\rb", "status"),
            ("a\0b", "status"),
            ("secret", "a\nb"),
            ("secret", "a\0b"),
            ("secret", "a\rb"),
            ("secret", "a\tb"),
        ] {
            assert!(
                matches!(request(password, command), Err(Error::Invalid(_))),
                "{password:?} {command:?}"
            );
        }
        let room = 515 - (4 + 5 + 10 + 1 + 1 + 6 + 1 + 1);
        assert!(request("secret", &"a".repeat(room)).is_ok());
        assert!(matches!(
            request("secret", &"a".repeat(room + 1)),
            Err(Error::Invalid(_))
        ));
    }

    #[test]
    fn quote_keeps_one_argument() {
        assert_eq!(quote("Sarge"), Ok("\"Sarge\"".into()));
        assert_eq!(quote("a b; quit // x"), Ok("\"a b; quit // x\"".into()));
        assert_eq!(quote(""), Ok("\"\"".into()));
        for bad in ["a\"b", "a\nb", "a\0b", "a\tb"] {
            assert!(matches!(quote(bad), Err(Error::Invalid(_))), "{bad:?}");
        }
    }

    /// The challenge reply for 42.
    const C: &[u8] = b"\xff\xff\xff\xffchallenge rcon 42\n\0";

    fn print(text: &str) -> Vec<u8> {
        [b"\xff\xff\xff\xffl", text.as_bytes(), b"\0\0"].concat()
    }

    fn ms(n: u64) -> Duration {
        Duration::from_millis(n)
    }

    /// Fragment `index` of `total` of split datagram `id`.
    fn frag(id: i32, index: u8, total: u8, payload: &[u8]) -> Vec<u8> {
        let mut out = b"\xfe\xff\xff\xff".to_vec();
        out.extend_from_slice(&id.to_le_bytes());
        out.push(index << 4 | total);
        out.extend_from_slice(payload);
        out
    }

    /// Runs the command `status` with password `secret` on a fake server.
    fn run(deadline_ms: u64) -> (JoinHandle<Result<Reply, Error>>, FakeServer) {
        let (net, server) = fake();
        let task = tokio::spawn(async move {
            let socket = net.open("h", 1).await?;
            command(socket, request("secret", "status")?, ms(deadline_ms)).await
        });
        (task, server)
    }

    /// Answers the challenge request with `C` and returns the rcon request.
    async fn challenged(server: &mut FakeServer) -> fake::Request {
        let challenge = server.request().await;
        assert_eq!(challenge.bytes, CHALLENGE_REQUEST);
        challenge.reply(C);
        server.request().await
    }

    /// Runs a command whose reply is the one `datagram`.
    async fn single(datagram: &[u8]) -> Result<Reply, Error> {
        let (task, mut server) = run(5000);
        challenged(&mut server).await.reply(datagram);
        task.await.unwrap()
    }

    #[tokio::test(start_paused = true)]
    async fn round_trip() {
        let (task, mut server) = run(5000);
        let challenge = server.request().await;
        assert_eq!(challenge.bytes, CHALLENGE_REQUEST);
        challenge.reply(C);
        let rcon = server.request().await;
        assert_eq!(rcon.bytes, b"\xff\xff\xff\xffrcon 42 \"secret\" status");
        // Replying through the challenge request reaches the task only on the same socket.
        assert!(challenge.reply(&print("hostname: x\n")));
        assert_eq!(task.await.unwrap(), Ok(Reply::Text("hostname: x\n".into())));
    }

    #[tokio::test(start_paused = true)]
    async fn empty_reply_is_empty_text() {
        assert_eq!(single(&print("")).await, Ok(Reply::Text("".into())));
    }

    #[tokio::test(start_paused = true)]
    async fn several_datagrams_are_joined() {
        let (task, mut server) = run(5000);
        let rcon = challenged(&mut server).await;
        rcon.reply(&print("a"));
        sleep(ms(50)).await;
        rcon.reply(&print("b"));
        assert_eq!(task.await.unwrap(), Ok(Reply::Text("ab".into())));
    }

    #[tokio::test(start_paused = true)]
    async fn split_reply_is_joined() {
        let (task, mut server) = run(5000);
        let rcon = challenged(&mut server).await;
        let long: String = (0..1399u32)
            .map(|i| char::from(b'a' + (i % 26) as u8))
            .collect();
        let whole = print(&long);
        let (head, tail) = whole.split_at(whole.len() / 2);
        rcon.reply(&print("a"));
        rcon.reply(&frag(7, 1, 2, tail));
        rcon.reply(&frag(7, 0, 2, head));
        rcon.reply(&print("z"));
        assert_eq!(task.await.unwrap(), Ok(Reply::Text(format!("a{long}z"))));
    }

    #[tokio::test(start_paused = true)]
    async fn a_lost_fragment_leaves_a_hole_in_the_text() {
        let (task, mut server) = run(5000);
        let rcon = challenged(&mut server).await;
        rcon.reply(&print("a"));
        rcon.reply(&frag(7, 0, 2, b"\xff\xff\xff\xfflhead"));
        rcon.reply(&print("z"));
        assert_eq!(task.await.unwrap(), Ok(Reply::Text("az".into())));
    }

    #[tokio::test(start_paused = true)]
    async fn a_reply_of_only_one_fragment_is_empty_text() {
        assert_eq!(
            single(&frag(7, 0, 2, b"\xff\xff\xff\xfflhead")).await,
            Ok(Reply::Text("".into()))
        );
    }

    #[tokio::test(start_paused = true)]
    async fn utf8_is_decoded() {
        assert_eq!(
            single(&print("J\u{f6}rg")).await,
            Ok(Reply::Text("J\u{f6}rg".into()))
        );
    }

    #[tokio::test(start_paused = true)]
    async fn bad_password() {
        assert_eq!(
            single(&print("Bad rcon_password.\n")).await,
            Ok(Reply::BadPassword)
        );
    }

    #[tokio::test(start_paused = true)]
    async fn refusals() {
        for text in [
            "Bad rcon_password.\nNo password set for this server.\n",
            "Bad rcon_password.\nNo privilege.\n",
            "You have been banned from this server.\n",
        ] {
            assert_eq!(single(&print(text)).await, Ok(Reply::Refused), "{text:?}");
        }
    }

    #[tokio::test(start_paused = true)]
    async fn ban_notice_answers_the_challenge_request() {
        let (task, mut server) = run(5000);
        server
            .request()
            .await
            .reply(b"\xff\xff\xff\xfflYou have been banned from this server.\n\0");
        assert_eq!(task.await.unwrap(), Ok(Reply::Refused));
        assert!(server.try_request().is_none());
    }

    #[tokio::test(start_paused = true)]
    async fn rejection_words_inside_output() {
        assert_eq!(
            single(&print("x\nBad rcon_password.\n")).await,
            Ok(Reply::Text("x\nBad rcon_password.\n".into()))
        );
    }

    #[tokio::test(start_paused = true)]
    async fn rejection_words_in_a_later_datagram_are_output() {
        let (task, mut server) = run(5000);
        let rcon = challenged(&mut server).await;
        rcon.reply(&print("a\n"));
        sleep(ms(50)).await;
        rcon.reply(&print("Bad rcon_password.\n"));
        assert_eq!(
            task.await.unwrap(),
            Ok(Reply::Text("a\nBad rcon_password.\n".into()))
        );
    }

    #[tokio::test(start_paused = true)]
    async fn bad_password_near_the_deadline_is_still_a_rejection() {
        let (task, mut server) = run(5000);
        let challenge = server.request().await;
        challenge.reply(C);
        let rcon = server.request().await;
        sleep_until(challenge.at + ms(4950)).await;
        rcon.reply(&print("Bad rcon_password.\n"));
        assert_eq!(task.await.unwrap(), Ok(Reply::BadPassword));
    }

    #[tokio::test(start_paused = true)]
    async fn bad_password_followed_by_junk_is_still_a_rejection() {
        let (task, mut server) = run(5000);
        let rcon = challenged(&mut server).await;
        rcon.reply(&print("Bad rcon_password.\n"));
        sleep(ms(10)).await;
        rcon.reply(b"hello");
        assert_eq!(task.await.unwrap(), Ok(Reply::BadPassword));
    }

    #[tokio::test(start_paused = true)]
    async fn bad_challenge_text_is_refused() {
        assert_eq!(
            single(&print("Bad rcon_password.\nBad challenge.\n")).await,
            Ok(Reply::Refused)
        );
    }

    #[tokio::test(start_paused = true)]
    async fn unknown_text_after_the_rejection_line_fails_closed() {
        assert_eq!(
            single(&print("Bad rcon_password.\nSomething new.\n")).await,
            Ok(Reply::BadPassword)
        );
    }

    #[tokio::test(start_paused = true)]
    async fn a_rejection_is_decided_without_the_quiet_wait() {
        let (task, mut server) = run(5000);
        let rcon = challenged(&mut server).await;
        let arrived = Instant::now();
        rcon.reply(&print("Bad rcon_password.\n"));
        assert_eq!(task.await.unwrap(), Ok(Reply::BadPassword));
        assert_eq!(Instant::now(), arrived);
    }

    #[tokio::test(start_paused = true)]
    async fn a_repeated_challenge_does_not_hide_a_rejection() {
        let (task, mut server) = run(5000);
        let rcon = challenged(&mut server).await;
        rcon.reply(C);
        rcon.reply(&print("Bad rcon_password.\n"));
        assert_eq!(task.await.unwrap(), Ok(Reply::BadPassword));
    }

    #[tokio::test(start_paused = true)]
    async fn a_repeated_challenge_between_output_is_skipped() {
        let (task, mut server) = run(5000);
        let rcon = challenged(&mut server).await;
        rcon.reply(&print("a"));
        rcon.reply(C);
        rcon.reply(&print("b"));
        assert_eq!(task.await.unwrap(), Ok(Reply::Text("ab".into())));
    }

    #[tokio::test(start_paused = true)]
    async fn rejected_challenge_is_a_protocol_error() {
        assert_eq!(
            single(b"\xff\xff\xff\xff9No challenge for your address.\n\0").await,
            Err(Error::Protocol)
        );
    }

    #[tokio::test(start_paused = true)]
    async fn reject_answering_the_challenge_request_is_a_protocol_error() {
        let (task, mut server) = run(5000);
        server
            .request()
            .await
            .reply(b"\xff\xff\xff\xff9No challenge for your address.\n\0");
        assert_eq!(task.await.unwrap(), Err(Error::Protocol));
        assert!(server.try_request().is_none());
    }

    #[tokio::test(start_paused = true)]
    async fn other_text_for_the_challenge_is_a_protocol_error() {
        let (task, mut server) = run(5000);
        server.request().await.reply(&print("hello"));
        assert_eq!(task.await.unwrap(), Err(Error::Protocol));
        assert!(server.try_request().is_none());
    }

    #[tokio::test(start_paused = true)]
    async fn silence_on_the_challenge_times_out() {
        let (task, mut server) = run(5000);
        let challenge = server.request().await;
        assert_eq!(task.await.unwrap(), Err(Error::Timeout));
        assert_eq!(Instant::now() - challenge.at, ms(5000));
        assert!(server.try_request().is_none());
    }

    #[tokio::test(start_paused = true)]
    async fn one_deadline_covers_both_steps() {
        let (task, mut server) = run(5000);
        let challenge = server.request().await;
        sleep(ms(4000)).await;
        challenge.reply(C);
        let rcon = server.request().await;
        assert_eq!(rcon.bytes, b"\xff\xff\xff\xffrcon 42 \"secret\" status");
        assert_eq!(task.await.unwrap(), Err(Error::Timeout));
        assert_eq!(Instant::now() - challenge.at, ms(5000));
    }

    #[tokio::test(start_paused = true)]
    async fn wrong_header_is_a_protocol_error() {
        assert_eq!(single(b"hello").await, Err(Error::Protocol));
    }

    const H: &[u8] = b"\xff\xff\xff\xff";
    const CH: &[u8] = b"\xff\xff\xff\xffA\x01\x02\x03\x04";

    /// The new info reply: "LAN Party #1" on de_dust2, 16 slots.
    fn info() -> Vec<u8> {
        [
            H,
            b"I\x30",
            b"LAN Party #1\0",
            b"de_dust2\0",
            b"cstrike\0",
            b"Counter-Strike\0",
            b"\x0a\x00",
            b"\x05\x10\x00dl\x00\x01",
            b"1.1.2.7\0",
            b"\x80\x87\x69",
        ]
        .concat()
    }

    /// The old info reply for the same server.
    fn old() -> Vec<u8> {
        [
            H,
            b"m",
            b"10.0.0.5:27015\0",
            b"LAN Party #1\0",
            b"de_dust2\0",
            b"cstrike\0",
            b"Counter-Strike\0",
            b"\x05\x10\x30dl\x00\x00\x01\x00",
        ]
        .concat()
    }

    /// The players reply: Sarge with 7, J\u{f6}rg with -3.
    fn players() -> Vec<u8> {
        [
            H,
            b"D\x02",
            b"\x00Sarge\0",
            &7i32.to_le_bytes(),
            &12.5f32.to_le_bytes(),
            b"\x01J\xc3\xb6rg\0",
            &(-3i32).to_le_bytes(),
            &0f32.to_le_bytes(),
        ]
        .concat()
    }

    fn run_status() -> (JoinHandle<Result<Status, Error>>, FakeServer) {
        let (net, server) = fake();
        let task = tokio::spawn(async move { status(net.open("h", 1).await?, ms(500)).await });
        (task, server)
    }

    fn assert_lan_party(status: Status) {
        assert_eq!(status.name.as_deref(), Some("LAN Party #1"));
        assert_eq!(status.map.as_deref(), Some("de_dust2"));
        assert_eq!(status.max_players, Some(16));
        let names: Vec<_> = status.players.iter().map(|p| p.name.as_str()).collect();
        assert_eq!(names, ["Sarge", "J\u{f6}rg"]);
        assert_eq!(status.players[1].score, Some(-3));
        assert!(status.vars.is_empty());
    }

    #[tokio::test(start_paused = true)]
    async fn status_without_challenges() {
        let (task, mut server) = run_status();
        let request = server.request().await;
        assert_eq!(request.bytes, a2s::info_request(None));
        request.reply(&info());
        let request = server.request().await;
        assert_eq!(request.bytes, a2s::players_request(None));
        request.reply(CH);
        let request = server.request().await;
        assert_eq!(request.bytes, a2s::players_request(Some([1, 2, 3, 4])));
        request.reply(&players());
        assert_lan_party(task.await.unwrap().unwrap());
    }

    #[tokio::test(start_paused = true)]
    async fn status_with_an_info_challenge_and_both_info_replies() {
        let (task, mut server) = run_status();
        server.request().await.reply(CH);
        let request = server.request().await;
        assert_eq!(request.bytes, a2s::info_request(Some([1, 2, 3, 4])));
        request.reply(&old());
        request.reply(&info());
        let request = server.request().await;
        assert_eq!(request.bytes, a2s::players_request(None));
        request.reply(&players());
        assert_lan_party(task.await.unwrap().unwrap());
    }

    #[tokio::test(start_paused = true)]
    async fn status_with_both_challenges_sends_four_requests() {
        let (task, mut server) = run_status();
        let request = server.request().await;
        assert_eq!(request.bytes, a2s::info_request(None));
        request.reply(CH);
        let request = server.request().await;
        assert_eq!(request.bytes, a2s::info_request(Some([1, 2, 3, 4])));
        request.reply(&info());
        let request = server.request().await;
        assert_eq!(request.bytes, a2s::players_request(None));
        request.reply(CH);
        let request = server.request().await;
        assert_eq!(request.bytes, a2s::players_request(Some([1, 2, 3, 4])));
        request.reply(&players());
        assert_lan_party(task.await.unwrap().unwrap());
        assert!(server.try_request().is_none());
    }

    #[tokio::test(start_paused = true)]
    async fn split_players_reply() {
        let (task, mut server) = run_status();
        server.request().await.reply(&info());
        let request = server.request().await;
        let whole = players();
        let (head, tail) = whole.split_at(10);
        request.reply(&frag(3, 0, 2, head));
        request.reply(&frag(3, 1, 2, tail));
        assert_lan_party(task.await.unwrap().unwrap());
    }

    #[tokio::test(start_paused = true)]
    async fn ban_notice_is_auth() {
        let (task, mut server) = run_status();
        server
            .request()
            .await
            .reply(b"\xff\xff\xff\xfflYou have been banned from this server.\n\0");
        assert_eq!(task.await.unwrap(), Err(Error::Auth));
    }

    #[tokio::test(start_paused = true)]
    async fn ban_notice_answering_the_players_request_is_auth() {
        let (task, mut server) = run_status();
        server.request().await.reply(&info());
        server
            .request()
            .await
            .reply(b"\xff\xff\xff\xfflYou have been banned from this server.\n\0");
        assert_eq!(task.await.unwrap(), Err(Error::Auth));
    }

    #[tokio::test(start_paused = true)]
    async fn second_challenge_for_one_request_is_a_protocol_error() {
        let (task, mut server) = run_status();
        server.request().await.reply(CH);
        server
            .request()
            .await
            .reply(b"\xff\xff\xff\xffA\x05\x06\x07\x08");
        assert_eq!(task.await.unwrap(), Err(Error::Protocol));
    }

    #[tokio::test(start_paused = true)]
    async fn a_repeated_status_challenge_is_skipped() {
        let (task, mut server) = run_status();
        server.request().await.reply(CH);
        let request = server.request().await;
        assert_eq!(request.bytes, a2s::info_request(Some([1, 2, 3, 4])));
        request.reply(CH);
        request.reply(&info());
        server.request().await.reply(&players());
        assert_lan_party(task.await.unwrap().unwrap());
        assert!(server.try_request().is_none());
    }

    #[tokio::test(start_paused = true)]
    async fn undecodable_answer_is_a_protocol_error() {
        let (task, mut server) = run_status();
        server.request().await.reply(b"\xff\xff\xff\xffZ");
        assert_eq!(task.await.unwrap(), Err(Error::Protocol));
    }

    #[tokio::test(start_paused = true)]
    async fn silence_times_out_after_the_wait() {
        let (task, mut server) = run_status();
        let request = server.request().await;
        assert_eq!(task.await.unwrap(), Err(Error::Timeout));
        assert_eq!(Instant::now() - request.at, ms(500));
    }

    #[tokio::test(start_paused = true)]
    async fn silence_after_info_times_out_at_the_same_instant() {
        let (task, mut server) = run_status();
        let first = server.request().await;
        sleep(ms(300)).await;
        first.reply(&info());
        server.request().await;
        assert_eq!(task.await.unwrap(), Err(Error::Timeout));
        assert_eq!(Instant::now() - first.at, ms(500));
    }
}
