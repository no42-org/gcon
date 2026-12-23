/*
 * Copyright 2026 Ronny Trommer <ronny@no42.org>
 * SPDX-License-Identifier: MIT
 */

pub(crate) mod dialect;
pub(crate) mod packet;
mod sha1;
pub(crate) mod status;

use crate::net::Socket;
use crate::protocol::{Reply, Request};
use crate::quake::dialect::{Dialect, PasswordForm, Quoting};
use crate::reply::{self, Collected, recv_by};
use crate::status::Status;
use crate::{Error, text};
use std::time::{Duration, SystemTime, UNIX_EPOCH};

/// The command and password as the game's bytes, or why they cannot be sent.
/// Checks the command, then the password, then the datagram length.
/// A dialect with a hashed password refuses a command the server would hash
/// differently. It answers a digest that does not match like a wrong password.
pub(crate) fn request(d: &Dialect, password: &str, command: &str) -> Result<Request, Error> {
    let command = encode_command(command)?;
    if matches!(d.password_form, PasswordForm::MvdsvDigest) && !packet::mvdsv_hashes(&command) {
        return Err(Error::Invalid(
            "command cannot be sent with a hashed password",
        ));
    }
    let password = encode_password(d, password)?;
    if !packet::command_fits(d, &password, &command) {
        return Err(Error::Invalid("command too long"));
    }
    Ok(Request { password, command })
}

/// The command as the game's bytes, or why it cannot be sent.
/// A line break ends the request line and a NUL truncates it, so control characters are refused.
fn encode_command(command: &str) -> Result<Vec<u8>, Error> {
    if command.contains(char::is_control) {
        return Err(Error::Invalid("command holds a control character"));
    }
    text::encode(command).ok_or(Error::Invalid(
        "command holds a character the game cannot take",
    ))
}

/// The password as the game's bytes. `Auth` if it is empty.
/// A plain password is a word on the request line, so only one the server reads
/// back unchanged is sent, because a changed one would be rejected. The server
/// splits its arguments at whitespace and quotes and ends one at `//` or `/*`.
/// ioquake3 turns bytes above 127 into `.` while reading the packet, and `%` where
/// the dialect says so.
/// A hashed password is never on the line, so every password of characters up to
/// U+00FF is taken, as Latin-1. One the server does not hold is a wrong password there.
fn encode_password(d: &Dialect, password: &str) -> Result<Vec<u8>, Error> {
    if password.is_empty() {
        return Err(Error::Auth);
    }
    match d.password_form {
        PasswordForm::Plain => {
            let kept =
                |c: char| c.is_ascii_graphic() && c != '"' && !(c == '%' && d.rewrites_percent);
            if !password.chars().all(kept) || password.contains("//") || password.contains("/*") {
                return Err(Error::Invalid("password cannot be sent to this game"));
            }
            Ok(password.as_bytes().to_vec())
        }
        PasswordForm::MvdsvDigest => text::encode(password).ok_or(Error::Invalid(
            "password holds a character the game cannot take",
        )),
    }
}

/// Quotes `value` as one console argument. Games that drop quotes get the value
/// unchanged, so a value that would split or change the command is `Error::Invalid`.
pub(crate) fn quote(d: &Dialect, value: &str) -> Result<String, Error> {
    // Quake 2 splits at every byte up to the space, so only printable ASCII
    // stays one argument there. A control character or NUL breaks every engine.
    let unquoted = |c: char| c.is_ascii_graphic() && !matches!(c, '"' | ';' | '$');
    // Outside quotes the engines read `//` and `/*` as the start of a comment.
    let comment = value.contains("//") || value.contains("/*");
    match d.quoting {
        Quoting::Kept if !value.contains(|c: char| c == '"' || c.is_control()) => {
            Ok(format!("\"{value}\""))
        }
        Quoting::Lost if !value.is_empty() && !comment && value.chars().all(unquoted) => {
            Ok(value.to_string())
        }
        _ => Err(Error::Invalid("value cannot be quoted for this game")),
    }
}

/// Sends one RCON command on `socket` and collects the reply.
/// Waits up to `deadline` after the send for the first datagram.
/// The reply ends when no datagram arrives for `QUIET`.
/// `Error::Timeout` if nothing arrives, or if datagrams keep arriving until `deadline`.
/// `Error::Protocol` if any datagram has the wrong header, or the reply exceeds 1 MiB.
pub(crate) async fn command(
    socket: &Socket,
    d: &Dialect,
    request: Request,
    deadline: Duration,
) -> Result<Reply, Error> {
    // Read here, after the wait in the queue: MVDSV refuses a time more than 60 s off.
    // A clock before 1970 sends 0, which the server refuses like a wrong password.
    let unix_time = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0, |since| since.as_secs());
    let datagram = packet::command(d, &request.password, &request.command, unix_time);
    socket.send(&datagram).await?;
    let by = reply::deadline_at(deadline);
    let collected = reply::collect(socket, by, |datagram, so_far| {
        so_far.extend_from_slice(packet::payload(d.reply_header, &datagram)?);
        Ok(None)
    })
    .await?;
    Ok(match collected {
        Collected::Text(bytes) => classify(d, text::decode(&bytes)),
        Collected::Done(reply) => reply,
    })
}

/// The reply text, with the fixed password rejections told apart:
/// `BadPassword` for one that stays, `Refused` for one that can pass.
fn classify(d: &Dialect, text: String) -> Reply {
    if text == d.bad_password && d.bad_password_latches {
        Reply::BadPassword
    } else if text == d.bad_password || d.no_password == Some(text.as_str()) {
        Reply::Refused
    } else {
        Reply::Text(text)
    }
}

/// Sends one status query on `socket` and waits up to `wait` for the reply datagram.
/// Closes the socket on return.
pub(crate) async fn status(socket: Socket, d: &Dialect, wait: Duration) -> Result<Status, Error> {
    let by = reply::deadline_at(wait);
    socket.send(&packet::status(d)).await?;
    let datagram = recv_by(&socket, by).await?.ok_or(Error::Timeout)?;
    status::parse(d, packet::payload(d.status_header, &datagram)?)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::net::fake::{FakeServer, fake};
    use crate::quake::dialect::{MVDSV, QUAKE2, QUAKE3, QUAKEWORLD};
    use crate::reply::QUIET;
    use tokio::task::JoinHandle;
    use tokio::time::Instant;
    use tokio::time::sleep;

    const P: &[u8] = b"\xff\xff\xff\xffprint\n";
    fn print(text: &str) -> Vec<u8> {
        [P, text.as_bytes()].concat()
    }

    fn ms(n: u64) -> Duration {
        Duration::from_millis(n)
    }

    fn run(
        d: &'static Dialect,
        deadline_ms: u64,
    ) -> (JoinHandle<Result<Reply, Error>>, FakeServer) {
        let (net, server) = fake();
        let task = tokio::spawn(async move {
            let socket = net.open("h", 1).await?;
            let request = Request {
                password: b"secret".to_vec(),
                command: b"status".to_vec(),
            };
            command(&socket, d, request, ms(deadline_ms)).await
        });
        (task, server)
    }

    fn run_status(d: &'static Dialect) -> (JoinHandle<Result<Status, Error>>, FakeServer) {
        let (net, server) = fake();
        let task = tokio::spawn(async move { status(net.open("h", 1).await?, d, ms(500)).await });
        (task, server)
    }

    /// Runs a one-reply exchange and returns what the command returned.
    async fn single(d: &'static Dialect, datagram: &[u8]) -> Result<Reply, Error> {
        let (task, mut server) = run(d, 5000);
        server.request().await.reply(datagram);
        task.await.unwrap()
    }

    #[tokio::test(start_paused = true)]
    async fn request_bytes() {
        let (_task, mut server) = run(&QUAKE3, 5000);
        assert_eq!(
            server.request().await.bytes,
            b"\xff\xff\xff\xffrcon secret status"
        );
    }

    #[tokio::test(start_paused = true)]
    async fn split_reply_is_joined() {
        let (task, mut server) = run(&QUAKE3, 5000);
        let request = server.request().await;
        request.reply(&print("foo\n"));
        request.reply(&print("bar\n"));
        assert_eq!(task.await.unwrap(), Ok(Reply::Text("foo\nbar\n".into())));
        assert_eq!(Instant::now() - request.at, QUIET);
    }

    #[tokio::test(start_paused = true)]
    async fn empty_reply_is_empty_text() {
        assert_eq!(
            single(&QUAKE3, &print("")).await,
            Ok(Reply::Text("".into()))
        );
    }

    #[tokio::test(start_paused = true)]
    async fn pause_shorter_than_quiet_is_joined() {
        let (task, mut server) = run(&QUAKE3, 5000);
        let request = server.request().await;
        request.reply(&print("foo"));
        sleep(ms(50)).await;
        request.reply(&print("bar"));
        assert_eq!(task.await.unwrap(), Ok(Reply::Text("foobar".into())));
    }

    #[tokio::test(start_paused = true)]
    async fn datagram_after_quiet_is_dropped() {
        let (task, mut server) = run(&QUAKE3, 5000);
        let request = server.request().await;
        request.reply(&print("a"));
        sleep(ms(300)).await;
        assert_eq!(task.await.unwrap(), Ok(Reply::Text("a".into())));
        assert!(!request.reply(&print("b")));
    }

    #[tokio::test(start_paused = true)]
    async fn silence_times_out_at_the_deadline() {
        let (task, mut server) = run(&QUAKE3, 5000);
        let request = server.request().await;
        assert_eq!(task.await.unwrap(), Err(Error::Timeout));
        assert_eq!(Instant::now() - request.at, ms(5000));
    }

    #[tokio::test(start_paused = true)]
    async fn slow_first_datagram_is_waited_for() {
        let (task, mut server) = run(&QUAKE3, 5000);
        let request = server.request().await;
        sleep(ms(3000)).await;
        request.reply(&print("ok"));
        assert_eq!(task.await.unwrap(), Ok(Reply::Text("ok".into())));
    }

    #[tokio::test(start_paused = true)]
    async fn endless_reply_times_out() {
        let (task, mut server) = run(&QUAKE3, 1000);
        let request = server.request().await;
        let feeder = tokio::spawn(async move {
            loop {
                request.reply(&print("x"));
                sleep(ms(50)).await;
            }
        });
        let start = Instant::now();
        assert_eq!(task.await.unwrap(), Err(Error::Timeout));
        assert_eq!(Instant::now() - start, ms(1000));
        feeder.abort();
    }

    #[tokio::test(start_paused = true)]
    async fn bad_password() {
        assert_eq!(
            single(&QUAKE3, &print("Bad rconpassword.\n")).await,
            Ok(Reply::BadPassword)
        );
    }

    #[tokio::test(start_paused = true)]
    async fn bad_password_words_inside_output() {
        assert_eq!(
            single(&QUAKE3, &print("Sarge: Bad rconpassword.\n")).await,
            Ok(Reply::Text("Sarge: Bad rconpassword.\n".into()))
        );
    }

    #[tokio::test(start_paused = true)]
    async fn no_password() {
        assert_eq!(
            single(&QUAKE3, &print("No rconpassword set on the server.\n")).await,
            Ok(Reply::Refused)
        );
    }

    #[tokio::test(start_paused = true)]
    async fn quake2_bad_password() {
        assert_eq!(
            single(&QUAKE2, &print("Bad rcon_password.\n")).await,
            Ok(Reply::BadPassword)
        );
    }

    #[tokio::test(start_paused = true)]
    async fn quakeworld_bad_password_is_refused_and_ends_in_nul() {
        assert_eq!(
            single(&QUAKEWORLD, b"\xff\xff\xff\xffnBad rcon_password.\n\0").await,
            Ok(Reply::Refused)
        );
    }

    #[tokio::test(start_paused = true)]
    async fn mvdsv_bad_password_is_refused() {
        assert_eq!(
            single(&MVDSV, b"\xff\xff\xff\xffnBad rcon_password.\n\0").await,
            Ok(Reply::Refused)
        );
    }

    #[tokio::test(start_paused = true)]
    async fn quakeworld_bad_password_words_inside_output() {
        assert_eq!(
            single(
                &QUAKEWORLD,
                b"\xff\xff\xff\xffnranger: Bad rcon_password.\n\0"
            )
            .await,
            Ok(Reply::Text("ranger: Bad rcon_password.\n".into()))
        );
    }

    #[tokio::test(start_paused = true)]
    async fn quakeworld_output_drops_the_nul_of_each_datagram() {
        let (task, mut server) = run(&QUAKEWORLD, 5000);
        let request = server.request().await;
        request.reply(b"\xff\xff\xff\xffnfoo\n\0");
        request.reply(b"\xff\xff\xff\xffnbar\n\0");
        assert_eq!(task.await.unwrap(), Ok(Reply::Text("foo\nbar\n".into())));
    }

    #[tokio::test(start_paused = true)]
    async fn reply_ending_near_the_deadline_is_a_timeout() {
        let (task, mut server) = run(&QUAKE3, 5000);
        let request = server.request().await;
        sleep(ms(4950)).await;
        request.reply(&print("late\n"));
        assert_eq!(task.await.unwrap(), Err(Error::Timeout));
        assert_eq!(Instant::now() - request.at, ms(5000));
    }

    #[tokio::test(start_paused = true)]
    async fn reply_above_one_mib_is_refused() {
        let (task, mut server) = run(&QUAKE3, 5000);
        let request = server.request().await;
        let chunk = print(&"x".repeat(60_000));
        for _ in 0..18 {
            request.reply(&chunk);
        }
        assert_eq!(task.await.unwrap(), Err(Error::Protocol));
    }

    #[tokio::test(start_paused = true)]
    async fn reply_of_one_mib_is_kept() {
        let (task, mut server) = run(&QUAKE3, 5000);
        let request = server.request().await;
        for _ in 0..16 {
            request.reply(&print(&"x".repeat(65_536)));
        }
        let Ok(Reply::Text(text)) = task.await.unwrap() else {
            panic!("a reply of 1 MiB is text");
        };
        assert_eq!(text.len(), 1 << 20);
    }

    #[tokio::test(start_paused = true)]
    async fn wrong_header() {
        assert_eq!(
            single(&QUAKE3, b"\xff\xff\xff\xffdisconnect").await,
            Err(Error::Protocol)
        );
    }

    #[tokio::test(start_paused = true)]
    async fn high_bytes_decode() {
        assert_eq!(
            single(&QUAKE3, &[P, b"J\xf6rg\n"].concat()).await,
            Ok(Reply::Text("J\u{f6}rg\n".into()))
        );
    }

    #[tokio::test(start_paused = true)]
    async fn status_request_and_reply() {
        let (task, mut server) = run_status(&QUAKE3);
        let request = server.request().await;
        assert_eq!(request.bytes, b"\xff\xff\xff\xffgetstatus");
        request.reply(b"\xff\xff\xff\xffstatusResponse\n\\mapname\\q3dm17\n");
        assert_eq!(task.await.unwrap().unwrap().map.as_deref(), Some("q3dm17"));
        assert_eq!(Instant::now() - request.at, Duration::ZERO);
    }

    #[tokio::test(start_paused = true)]
    async fn quakeworld_status_header() {
        let (task, mut server) = run_status(&QUAKEWORLD);
        server
            .request()
            .await
            .reply(b"\xff\xff\xff\xffn\\map\\dm4\n");
        assert_eq!(task.await.unwrap().unwrap().map.as_deref(), Some("dm4"));
    }

    #[tokio::test(start_paused = true)]
    async fn quakeworld_status_ends_in_nul() {
        let (task, mut server) = run_status(&QUAKEWORLD);
        server
            .request()
            .await
            .reply(b"\xff\xff\xff\xffn\\map\\dm4\n17 5 3 25 \"player\" \"base\" 4 4\n\0");
        let status = task.await.unwrap().unwrap();
        assert_eq!(status.map.as_deref(), Some("dm4"));
        assert_eq!(status.players.len(), 1);
    }

    #[tokio::test(start_paused = true)]
    async fn status_silence() {
        let (task, mut server) = run_status(&QUAKE3);
        let request = server.request().await;
        assert_eq!(task.await.unwrap().unwrap_err(), Error::Timeout);
        assert_eq!(Instant::now() - request.at, ms(500));
    }

    #[tokio::test(start_paused = true)]
    async fn status_wrong_header() {
        let (task, mut server) = run_status(&QUAKE3);
        server.request().await.reply(&print("x"));
        assert_eq!(task.await.unwrap().unwrap_err(), Error::Protocol);
    }

    #[test]
    fn mvdsv_refuses_what_the_digest_cannot_cover() {
        let long = ["a"; 79].join(" ");
        for command in ["say \"hi\"", "say //b", "say a\u{ff}b", long.as_str()] {
            assert_eq!(
                request(&MVDSV, "secret", command).err(),
                Some(Error::Invalid(
                    "command cannot be sent with a hashed password"
                )),
                "{command}"
            );
            assert!(request(&QUAKEWORLD, "secret", command).is_ok(), "{command}");
        }
    }

    /// Each of these came back as output from MVDSV 1.11 in the lab.
    #[test]
    fn mvdsv_takes_what_the_server_reads_as_plain_words() {
        let longest = ["a"; 78].join(" ");
        for command in [
            "echo http://x a//b a/*b c\"d",
            "echo a /* b",
            " echo  lead trail ",
            "echo a;b $x",
            longest.as_str(),
        ] {
            assert!(request(&MVDSV, "secret", command).is_ok(), "{command}");
        }
    }

    #[tokio::test(start_paused = true)]
    async fn mvdsv_request_is_stamped_with_the_system_clock() {
        let (_task, mut server) = run(&MVDSV, 5000);
        let bytes = server.request().await.bytes;
        let line = bytes.strip_prefix(b"\xff\xff\xff\xffrcon ").unwrap();
        assert_eq!(&line[56..], b" status");
        let stamp = std::str::from_utf8(&line[40..56]).unwrap();
        let sent = u64::from_str_radix(stamp, 16).unwrap().swap_bytes();
        let now = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap()
            .as_secs();
        assert!(now.abs_diff(sent) <= 5);
        assert!(!bytes.windows(6).any(|w| w == b"secret"));
    }

    #[test]
    fn mvdsv_takes_any_password_it_can_encode() {
        let long = "p".repeat(2000);
        for password in [
            "my pass",
            " x ",
            "a\"b",
            "50%",
            "a//b",
            "a/*b",
            "tab\there",
            long.as_str(),
        ] {
            let sent = request(&MVDSV, password, "status").ok().map(|r| r.password);
            assert_eq!(sent.as_deref(), Some(password.as_bytes()), "{password:?}");
        }
        let sent = request(&MVDSV, "J\u{f6}rg", "status")
            .ok()
            .map(|r| r.password);
        assert_eq!(sent.as_deref(), Some(&b"J\xf6rg"[..]));
    }

    #[test]
    fn mvdsv_refuses_a_password_it_cannot_encode() {
        assert_eq!(
            request(&MVDSV, "caf\u{e9} \u{20ac}", "status").err(),
            Some(Error::Invalid(
                "password holds a character the game cannot take"
            ))
        );
        assert_eq!(request(&MVDSV, "", "status").err(), Some(Error::Auth));
    }

    #[test]
    fn plain_form_keeps_its_password_rule() {
        for password in ["my pass", "a\"b", "a//b", "a/*b", "J\u{f6}rg", "tab\there"] {
            assert_eq!(
                request(&QUAKEWORLD, password, "status").err(),
                Some(Error::Invalid("password cannot be sent to this game")),
                "{password:?}"
            );
        }
        assert_eq!(
            request(&QUAKE3, "50%", "status").err(),
            Some(Error::Invalid("password cannot be sent to this game"))
        );
        assert!(request(&QUAKEWORLD, "50%", "status").is_ok());
    }
}
