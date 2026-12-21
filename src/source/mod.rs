/*
 * Copyright 2026 Ronny Trommer <ronny@no42.org>
 * SPDX-License-Identifier: MIT
 */

#[cfg(test)]
pub(crate) mod fixtures;
pub(crate) mod packet;
pub(crate) mod split;

use crate::Error;
use crate::a2s;
use crate::net::{Network, Socket, Stream};
use crate::protocol::{Reply, Request};
use crate::reply::{MAX_REPLY, QUIET, deadline_at};
use crate::status::Status;
use crate::text::decode_utf8;
use packet::{AUTH, AUTH_RESPONSE, COMMAND, Decoder, MARKER_TAIL, MAX_BODY, Packet, RESPONSE};
use split::Reassembler;
use std::time::Duration;
use tokio::time::{Instant, timeout_at};

/// The longest command the client sends, in bytes.
const MAX_COMMAND: usize = 510;

/// The id of the auth response that rejects the password.
const REJECTED: i32 = -1;

/// Checks the command, then the password, and returns both as bytes. Sends nothing.
/// `Error::Invalid` for a command that holds a control character, is empty, or is
/// above 510 bytes.
/// `Error::Auth` for an empty password.
/// `Error::Invalid` for a password that holds a NUL or is above 1010 bytes.
pub(crate) fn request(password: &str, command: &str) -> Result<Request, Error> {
    // A line break ends the console line and a NUL ends the packet body.
    if command.contains(char::is_control) {
        return Err(Error::Invalid("command holds a control character"));
    }
    if command.is_empty() {
        return Err(Error::Invalid("command is empty"));
    }
    if command.len() > MAX_COMMAND {
        return Err(Error::Invalid("command too long"));
    }
    if password.is_empty() {
        return Err(Error::Auth);
    }
    if password.contains('\0') || password.len() > MAX_BODY {
        return Err(Error::Invalid("password cannot be sent to this game"));
    }
    Ok(Request {
        password: password.as_bytes().to_vec(),
        command: command.as_bytes().to_vec(),
    })
}

/// `value` as one console argument, or `Error::Invalid`.
/// A quote or a control character would end the argument.
pub(crate) fn quote(value: &str) -> Result<String, Error> {
    if value.contains(|c: char| c == '"' || c.is_control()) {
        return Err(Error::Invalid("value cannot be quoted for this game"));
    }
    Ok(format!("\"{value}\""))
}

/// The name CS:GO gives the one players entry that only states the slots.
const MAX_PLAYERS_ENTRY: &str = "Max Players";

/// Runs one status query on `socket`: info, then players. Closes the socket on return.
/// Ends `wait` after the first send.
/// A players query without an answer gives the status with an empty player list,
/// at the end of `wait`.
/// The one entry CS:GO sends in place of its players, named `Max Players` with the
/// slot count as score, is no player. Any other players reply is kept as it is.
/// `Error::Auth` if the server answers with text, such as `Banned by server`.
/// `Error::Timeout` if the info answer is missing at the end of `wait`.
/// `Error::Protocol` for an answer that cannot be decoded, a compressed split reply,
/// or a second, different challenge for one request.
pub(crate) async fn status(socket: Socket, wait: Duration) -> Result<Status, Error> {
    let mut split = Reassembler::default();
    let (mut status, players) = a2s::status(socket, wait, |datagram| split.push(datagram)).await?;
    status.players = players.unwrap_or_default();
    if let [only] = status.players.as_slice() {
        let slots = status.max_players.and_then(|max| i32::try_from(max).ok());
        if only.name == MAX_PLAYERS_ENTRY && only.score.is_some() && only.score == slots {
            status.players.clear();
        }
    }
    Ok(status)
}

/// The connection to one server and what the client knows about it.
pub(crate) struct Session {
    stream: Stream,
    decoder: Decoder,
    /// The last packet id this connection used. 0 before the first.
    last_id: i32,
    /// Whether this connection has sent the password and the server accepted it.
    authenticated: bool,
    /// Whether the last command ended cleanly: its marker answer ended in
    /// `MARKER_TAIL` and no byte of the server is left over.
    in_step: bool,
}

/// `kept` if the server has not closed it and nothing is unread, otherwise a new connection.
/// Sends nothing.
/// A host that does not resolve, and a refused or unreachable server, are `Error::Timeout`.
pub(crate) async fn open(
    network: &Network,
    host: &str,
    port: u16,
    kept: Option<Session>,
) -> Result<Session, Error> {
    if let Some(mut session) = kept {
        if session.stream.is_idle() {
            return Ok(session);
        }
    }
    Ok(Session {
        stream: network.connect(host, port).await?,
        decoder: Decoder::default(),
        last_id: 0,
        authenticated: false,
        in_step: false,
    })
}

/// What the server sent next.
enum Next {
    Packet(Packet),
    /// The server closed the connection.
    Closed,
    /// No whole packet arrived in time.
    Late,
}

impl Session {
    /// Runs one command, after the password if this connection has not sent it yet.
    /// `deadline` counts from the first send and covers both.
    ///
    /// `Reply::BadPassword` if the server rejects the password, `Reply::Refused` if it
    /// closes the connection instead of answering it. The command is then not sent.
    /// `Error::Timeout` if the password or the command gets no answer in time, or the
    /// server closes the connection before the first reply packet.
    /// After the first reply packet the reply ends with the answer to an end marker.
    /// A server that closes or goes silent then gives the text so far.
    /// `Error::Protocol` for an unexpected packet or a reply above 1 MiB.
    pub(crate) async fn command(
        &mut self,
        request: Request,
        deadline: Duration,
    ) -> Result<Reply, Error> {
        let by = deadline_at(deadline);
        self.in_step = false;
        if !self.authenticated {
            if let Some(refusal) = self.authenticate(&request.password, by).await? {
                return Ok(refusal);
            }
        }
        let text = self.exchange(&request.command, by).await?;
        Ok(Reply::Text(decode_utf8(&text)))
    }

    /// The session, if the last command left it in step with the server.
    pub(crate) fn into_kept(self) -> Option<Session> {
        self.in_step.then_some(self)
    }

    /// Sends the password and reads the verdict.
    /// `Some(reply)` if the server rejected or refused it, `None` once accepted.
    async fn authenticate(&mut self, password: &[u8], by: Instant) -> Result<Option<Reply>, Error> {
        let a = self.next_id();
        self.stream.send(&packet::encode(a, AUTH, password)).await?;
        loop {
            match self.next(by).await? {
                // Source 1 sends an empty response value before the verdict. CS2 does not.
                // Its id on a failed auth is in no capture, so any response value is
                // skipped. A strict check could turn a rejection into `Error::Protocol`,
                // which does not latch, and the wrong password would be sent again.
                // A skipped packet never becomes output and never authenticates.
                Next::Packet(Packet { kind: RESPONSE, .. }) => {}
                Next::Packet(Packet {
                    kind: AUTH_RESPONSE,
                    id,
                    ..
                }) if id == a => {
                    self.authenticated = true;
                    return Ok(None);
                }
                Next::Packet(Packet {
                    kind: AUTH_RESPONSE,
                    id: REJECTED,
                    ..
                }) => return Ok(Some(Reply::BadPassword)),
                Next::Packet(_) => return Err(Error::Protocol),
                Next::Closed => return Ok(Some(Reply::Refused)),
                Next::Late => return Err(Error::Timeout),
            }
        }
    }

    /// Sends the command and collects its reply as bytes.
    /// The server marks no end, so after the first reply packet the client sends an
    /// empty response value, the marker. The server answers it after the whole reply.
    /// Source 1 mirrors the marker and then sends `MARKER_TAIL`. CS2 sends `MARKER_TAIL` alone.
    /// Sets `in_step` only when that tail arrives and nothing follows it.
    async fn exchange(&mut self, command: &[u8], by: Instant) -> Result<Vec<u8>, Error> {
        let c = self.next_id();
        self.stream
            .send(&packet::encode(c, COMMAND, command))
            .await?;
        let mut text = match self.next(by).await? {
            Next::Packet(Packet {
                kind: RESPONSE,
                id,
                body,
            }) if id == c => body,
            Next::Packet(_) => return Err(Error::Protocol),
            Next::Closed | Next::Late => return Err(Error::Timeout),
        };

        // A command such as `changelevel` may close the connection right after its reply.
        let m = self.next_id();
        if self
            .stream
            .send(&packet::encode(m, RESPONSE, b""))
            .await
            .is_err()
        {
            return Ok(text);
        }
        let marker_answer = loop {
            match self.next(by).await? {
                Next::Packet(Packet {
                    kind: RESPONSE,
                    id,
                    body,
                }) if id == c => {
                    text.extend_from_slice(&body);
                    if text.len() > MAX_REPLY {
                        return Err(Error::Protocol);
                    }
                }
                Next::Packet(Packet {
                    kind: RESPONSE,
                    id,
                    body,
                }) if id == m => break body,
                Next::Packet(_) => return Err(Error::Protocol),
                Next::Closed | Next::Late => return Ok(text),
            }
        };

        // The reply is complete once the marker is answered, and the command ran.
        // Anything but the tail, an error included, costs only the connection.
        let tail_arrived = marker_answer == MARKER_TAIL
            || matches!(
                self.next((Instant::now() + QUIET).min(by)).await,
                Ok(Next::Packet(Packet { kind: RESPONSE, id, body })) if id == m && body == MARKER_TAIL
            );
        self.in_step = tail_arrived && self.decoder.is_empty();
        Ok(text)
    }

    /// The next whole packet, waiting until `by` at most.
    /// `Error::Protocol` if the bytes cannot be cut into packets. The stream is then
    /// unusable, and `in_step` stays false.
    async fn next(&mut self, by: Instant) -> Result<Next, Error> {
        loop {
            if let Some(packet) = self.decoder.next()? {
                return Ok(Next::Packet(packet));
            }
            match timeout_at(by, self.stream.recv()).await {
                Ok(read) => match read? {
                    Some(bytes) => self.decoder.push(&bytes),
                    None => return Ok(Next::Closed),
                },
                Err(_) => return Ok(Next::Late),
            }
        }
    }

    /// A new packet id. Counts up from 1 and wraps to 1, so it is never 0 or negative,
    /// which keeps it apart from the rejection id -1.
    fn next_id(&mut self) -> i32 {
        self.last_id = if self.last_id == i32::MAX {
            1
        } else {
            self.last_id + 1
        };
        self.last_id
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::a2s::fixtures::{CH, assert_lan_party, info, players};
    use crate::net::fake::{self, Connection, FakeServer, fake};
    use fixtures::{packet, packet_at, serve_auth};
    use packet::encode;
    use tokio::task::JoinHandle;
    use tokio::time::{sleep, sleep_until};

    #[test]
    fn request_checks() {
        assert!(request("secret", "status").is_ok());
        assert!(request("pass word \"x\"", "say \"hi\"; echo done").is_ok());
        assert_eq!(
            request("J\u{f6}rg", "say gr\u{fc}\u{df}e").map(|r| r.command),
            Ok("say gr\u{fc}\u{df}e".as_bytes().to_vec())
        );
        assert_eq!(request("", "status").err(), Some(Error::Auth));
        for (password, command) in [
            ("a\0b", "status"),
            ("secret", ""),
            ("secret", "a\nb"),
            ("secret", "a\rb"),
            ("secret", "a\0b"),
            ("secret", "a\tb"),
        ] {
            assert!(
                matches!(request(password, command), Err(Error::Invalid(_))),
                "{password:?} {command:?}"
            );
        }
        assert!(request(&"p".repeat(1010), "status").is_ok());
        assert!(matches!(
            request(&"p".repeat(1011), "status"),
            Err(Error::Invalid(_))
        ));
        assert!(request("secret", &"a".repeat(510)).is_ok());
        assert!(matches!(
            request("secret", &"a".repeat(511)),
            Err(Error::Invalid(_))
        ));
        // Lengths count bytes: 255 two-byte characters fit, 256 do not.
        assert!(request("secret", &"\u{f6}".repeat(255)).is_ok());
        assert!(matches!(
            request("secret", &"\u{f6}".repeat(256)),
            Err(Error::Invalid(_))
        ));
        // The command is checked before the password, as in goldsrc::request.
        assert!(matches!(request("", "a\nb"), Err(Error::Invalid(_))));
    }

    #[test]
    fn quote_keeps_one_argument() {
        assert_eq!(quote("Sarge"), Ok("\"Sarge\"".into()));
        assert_eq!(quote("a b; quit // x"), Ok("\"a b; quit // x\"".into()));
        assert_eq!(quote(""), Ok("\"\"".into()));
        for bad in ["a\"b", "a\nb", "a\rb", "a\0b", "a\tb"] {
            assert!(matches!(quote(bad), Err(Error::Invalid(_))), "{bad:?}");
        }
    }

    fn ms(n: u64) -> Duration {
        Duration::from_millis(n)
    }

    type Run = JoinHandle<(Result<Reply, Error>, Session)>;

    /// Opens a session on `network`, taking `kept` if it can, and runs the command
    /// `status` with password `secret` in a task. The task returns the session too.
    fn run_on(network: &Network, kept: Option<Session>, deadline_ms: u64) -> Run {
        let network = network.clone();
        tokio::spawn(async move {
            let mut session = open(&network, "h", 27015, kept).await.unwrap();
            let request = request("secret", "status").unwrap();
            let reply = session.command(request, ms(deadline_ms)).await;
            (reply, session)
        })
    }

    /// `run_on` a new fake network.
    fn run(deadline_ms: u64) -> (Run, FakeServer) {
        let (network, server) = fake();
        (run_on(&network, None, deadline_ms), server)
    }

    /// Reads the command packet, checks it, and returns its id.
    async fn command_id(connection: &mut Connection) -> i32 {
        let command = packet(connection).await;
        assert_eq!(
            (command.kind, command.body.as_slice()),
            (COMMAND, &b"status"[..])
        );
        command.id
    }

    /// Reads the marker packet, checks it, and returns its id.
    async fn marker_id(connection: &mut Connection) -> i32 {
        let marker = packet(connection).await;
        assert_eq!((marker.kind, marker.body.as_slice()), (RESPONSE, &b""[..]));
        marker.id
    }

    /// Answers the command with `text` as one response value, then the marker
    /// the Source 1 way: its mirror, then `MARKER_TAIL`.
    async fn serve_command(connection: &mut Connection, text: &[u8]) {
        let c = command_id(connection).await;
        connection.send(&encode(c, RESPONSE, text));
        let m = marker_id(connection).await;
        connection.send(&encode(m, RESPONSE, b""));
        connection.send(&encode(m, RESPONSE, MARKER_TAIL));
    }

    /// Runs one whole Source 1 exchange with the reply "x" on a new connection.
    /// Returns the kept session and the server end of its connection.
    async fn first_exchange(network: &Network, server: &mut FakeServer) -> (Session, Connection) {
        let task = run_on(network, None, 5000);
        let mut connection = server.connection().await;
        serve_auth(&mut connection).await;
        serve_command(&mut connection, b"x").await;
        let (reply, session) = task.await.unwrap();
        assert_eq!(reply, Ok(Reply::Text("x".into())));
        (session.into_kept().expect("in step"), connection)
    }

    /// Sends `bytes` as two reads, cut in the middle.
    fn send_halves(connection: &Connection, bytes: &[u8]) {
        let (head, tail) = bytes.split_at(bytes.len() / 2);
        connection.send(head);
        connection.send(tail);
    }

    fn text(s: &str) -> Result<Reply, Error> {
        Ok(Reply::Text(s.into()))
    }

    #[tokio::test(start_paused = true)]
    async fn round_trip_on_source_1() {
        let (task, mut server) = run(5000);
        let mut connection = server.connection().await;
        serve_auth(&mut connection).await;
        let command = packet(&mut connection).await;
        assert_eq!((command.kind, command.body.as_slice()), (2, &b"status"[..]));
        assert!(connection.try_received().is_none(), "no marker yet");
        connection.send(&encode(command.id, RESPONSE, b"hostname: x\n"));
        let marker = packet(&mut connection).await;
        assert_eq!((marker.kind, marker.body.as_slice()), (RESPONSE, &b""[..]));
        assert_ne!(marker.id, command.id);
        connection.send(&encode(marker.id, RESPONSE, b""));
        connection.send(&encode(marker.id, RESPONSE, MARKER_TAIL));
        let (reply, session) = task.await.unwrap();
        assert_eq!(reply, text("hostname: x\n"));
        assert!(session.into_kept().is_some());
    }

    #[tokio::test(start_paused = true)]
    async fn round_trip_on_cs2() {
        let (task, mut server) = run(5000);
        let mut connection = server.connection().await;
        let auth = packet(&mut connection).await;
        connection.send(&encode(auth.id, AUTH_RESPONSE, b""));
        let c = command_id(&mut connection).await;
        connection.send(&encode(c, RESPONSE, b"hostname: x\n"));
        let m = marker_id(&mut connection).await;
        connection.send(&encode(m, RESPONSE, MARKER_TAIL));
        let tail_sent = Instant::now();
        let (reply, session) = task.await.unwrap();
        assert_eq!(reply, text("hostname: x\n"));
        // MARKER_TAIL alone ends the reply. There is no quiet wait for a second packet.
        assert_eq!(Instant::now(), tail_sent);
        assert!(session.into_kept().is_some());
    }

    #[tokio::test(start_paused = true)]
    async fn ids_are_positive_and_distinct() {
        let (network, mut server) = fake();
        let task = run_on(&network, None, 5000);
        let mut connection = server.connection().await;
        let a = serve_auth(&mut connection).await;
        let c = command_id(&mut connection).await;
        connection.send(&encode(c, RESPONSE, b""));
        let m = marker_id(&mut connection).await;
        connection.send(&encode(m, RESPONSE, MARKER_TAIL));
        let (_, session) = task.await.unwrap();
        assert!(a > 0 && c > 0 && m > 0, "{a} {c} {m}");
        assert!(a != c && c != m && a != m, "{a} {c} {m}");

        // Ids wrap to 1 and never reach 0 or below.
        let mut session = session.into_kept().unwrap();
        session.last_id = i32::MAX - 1;
        let task = run_on(&network, Some(session), 5000);
        let c = command_id(&mut connection).await;
        connection.send(&encode(c, RESPONSE, b""));
        let m = marker_id(&mut connection).await;
        connection.send(&encode(m, RESPONSE, MARKER_TAIL));
        assert_eq!(task.await.unwrap().0, text(""));
        assert_eq!((c, m), (i32::MAX, 1));
    }

    #[tokio::test(start_paused = true)]
    async fn the_marker_waits_for_the_first_reply_packet() {
        let (task, mut server) = run(5000);
        let mut connection = server.connection().await;
        serve_auth(&mut connection).await;
        let (command, sent) = packet_at(&mut connection).await;
        sleep(ms(300)).await;
        assert!(
            connection.try_received().is_none(),
            "no marker before the reply"
        );
        connection.send(&encode(command.id, RESPONSE, b"x"));
        let (marker, marker_sent) = packet_at(&mut connection).await;
        assert_eq!(marker_sent - sent, ms(300));
        connection.send(&encode(marker.id, RESPONSE, MARKER_TAIL));
        assert_eq!(task.await.unwrap().0, text("x"));
    }

    #[tokio::test(start_paused = true)]
    async fn a_second_command_sends_no_password() {
        let (network, mut server) = fake();
        let (kept, mut connection) = first_exchange(&network, &mut server).await;
        let task = run_on(&network, Some(kept), 5000);
        serve_command(&mut connection, b"y").await;
        let (reply, session) = task.await.unwrap();
        assert_eq!(reply, text("y"));
        assert!(
            connection.try_received().is_none(),
            "command and marker only"
        );
        assert!(server.try_connection().is_none());
        assert!(session.into_kept().is_some());
    }

    #[tokio::test(start_paused = true)]
    async fn no_output_is_empty_text() {
        let (task, mut server) = run(5000);
        let mut connection = server.connection().await;
        serve_auth(&mut connection).await;
        serve_command(&mut connection, b"").await;
        let (reply, session) = task.await.unwrap();
        assert_eq!(reply, text(""));
        assert!(session.into_kept().is_some());
    }

    #[tokio::test(start_paused = true)]
    async fn several_packets_are_joined() {
        let (task, mut server) = run(5000);
        let mut connection = server.connection().await;
        serve_auth(&mut connection).await;
        let c = command_id(&mut connection).await;
        connection.send(&encode(c, RESPONSE, b"a"));
        let m = marker_id(&mut connection).await;
        connection.send(&encode(c, RESPONSE, b"b"));
        connection.send(&encode(c, RESPONSE, b"c"));
        connection.send(&encode(m, RESPONSE, b""));
        connection.send(&encode(m, RESPONSE, MARKER_TAIL));
        let (reply, session) = task.await.unwrap();
        assert_eq!(reply, text("abc"));
        assert!(session.into_kept().is_some());
    }

    #[tokio::test(start_paused = true)]
    async fn a_character_cut_across_packets_is_whole() {
        let (task, mut server) = run(5000);
        let mut connection = server.connection().await;
        serve_auth(&mut connection).await;
        let c = command_id(&mut connection).await;
        connection.send(&encode(c, RESPONSE, b"J\xc3"));
        let m = marker_id(&mut connection).await;
        connection.send(&encode(c, RESPONSE, b"\xb6rg"));
        connection.send(&encode(m, RESPONSE, MARKER_TAIL));
        assert_eq!(task.await.unwrap().0, text("J\u{f6}rg"));
    }

    #[tokio::test(start_paused = true)]
    async fn a_packet_cut_across_reads() {
        let (task, mut server) = run(5000);
        let mut connection = server.connection().await;
        let auth = packet(&mut connection).await;
        send_halves(&connection, &encode(auth.id, RESPONSE, b""));
        send_halves(&connection, &encode(auth.id, AUTH_RESPONSE, b""));
        let c = command_id(&mut connection).await;
        send_halves(&connection, &encode(c, RESPONSE, b"hello"));
        let m = marker_id(&mut connection).await;
        send_halves(&connection, &encode(c, RESPONSE, b" world"));
        send_halves(&connection, &encode(m, RESPONSE, b""));
        send_halves(&connection, &encode(m, RESPONSE, MARKER_TAIL));
        let (reply, session) = task.await.unwrap();
        assert_eq!(reply, text("hello world"));
        assert!(session.into_kept().is_some());
    }

    #[tokio::test(start_paused = true)]
    async fn all_packets_in_one_read() {
        let (task, mut server) = run(5000);
        let mut connection = server.connection().await;
        let auth = packet(&mut connection).await;
        let mut accepted = encode(auth.id, RESPONSE, b"");
        accepted.extend(encode(auth.id, AUTH_RESPONSE, b""));
        connection.send(&accepted);
        let c = command_id(&mut connection).await;
        connection.send(&encode(c, RESPONSE, b"a"));
        let m = marker_id(&mut connection).await;
        let mut rest = encode(c, RESPONSE, b"b");
        rest.extend(encode(m, RESPONSE, b""));
        rest.extend(encode(m, RESPONSE, MARKER_TAIL));
        connection.send(&rest);
        let (reply, session) = task.await.unwrap();
        assert_eq!(reply, text("ab"));
        assert!(session.into_kept().is_some());
    }

    #[tokio::test(start_paused = true)]
    async fn one_huge_packet() {
        let (task, mut server) = run(5000);
        let mut connection = server.connection().await;
        let auth = packet(&mut connection).await;
        connection.send(&encode(auth.id, AUTH_RESPONSE, b""));
        let c = command_id(&mut connection).await;
        connection.send(&encode(c, RESPONSE, &[b'x'; 361_350]));
        let m = marker_id(&mut connection).await;
        connection.send(&encode(m, RESPONSE, MARKER_TAIL));
        let (reply, session) = task.await.unwrap();
        assert_eq!(reply, Ok(Reply::Text("x".repeat(361_350))));
        assert!(session.into_kept().is_some());
    }

    #[tokio::test(start_paused = true)]
    async fn bad_password() {
        let (task, mut server) = run(5000);
        let mut connection = server.connection().await;
        let auth = packet(&mut connection).await;
        connection.send(&encode(auth.id, RESPONSE, b""));
        connection.send(&encode(-1, AUTH_RESPONSE, b""));
        let (reply, session) = task.await.unwrap();
        assert_eq!(reply, Ok(Reply::BadPassword));
        assert!(connection.try_received().is_none(), "no command sent");
        assert!(session.into_kept().is_none());
    }

    #[tokio::test(start_paused = true)]
    async fn a_response_value_with_a_foreign_id_does_not_hide_the_rejection() {
        let (task, mut server) = run(5000);
        let mut connection = server.connection().await;
        let auth = packet(&mut connection).await;
        connection.send(&encode(auth.id + 7, RESPONSE, b""));
        connection.send(&encode(-1, AUTH_RESPONSE, b""));
        let (reply, session) = task.await.unwrap();
        assert_eq!(reply, Ok(Reply::BadPassword));
        assert!(connection.try_received().is_none(), "no command sent");
        assert!(session.into_kept().is_none());
    }

    #[tokio::test(start_paused = true)]
    async fn closed_after_the_password_is_refused() {
        let (task, mut server) = run(5000);
        let mut connection = server.connection().await;
        let (_, sent) = packet_at(&mut connection).await;
        connection.close();
        let (reply, session) = task.await.unwrap();
        // A command sent on the closed connection would have failed as `Error::Timeout`.
        assert_eq!(reply, Ok(Reply::Refused));
        assert_eq!(Instant::now(), sent);
        assert!(session.into_kept().is_none());
    }

    #[tokio::test(start_paused = true)]
    async fn silence_after_the_password_times_out() {
        let (task, mut server) = run(5000);
        let mut connection = server.connection().await;
        let (_, sent) = packet_at(&mut connection).await;
        let (reply, session) = task.await.unwrap();
        assert_eq!(reply, Err(Error::Timeout));
        assert_eq!(Instant::now() - sent, ms(5000));
        assert!(connection.try_received().is_none(), "no command sent");
        assert!(session.into_kept().is_none());
    }

    #[tokio::test(start_paused = true)]
    async fn one_deadline_covers_password_and_command() {
        let (task, mut server) = run(5000);
        let mut connection = server.connection().await;
        let (auth, sent) = packet_at(&mut connection).await;
        sleep_until(sent + ms(4000)).await;
        connection.send(&encode(auth.id, RESPONSE, b""));
        connection.send(&encode(auth.id, AUTH_RESPONSE, b""));
        command_id(&mut connection).await;
        let (reply, session) = task.await.unwrap();
        assert_eq!(reply, Err(Error::Timeout));
        assert_eq!(Instant::now() - sent, ms(5000));
        assert!(session.into_kept().is_none());
    }

    #[tokio::test(start_paused = true)]
    async fn slow_steps_within_the_deadline_succeed() {
        // The four answers: the password accepted, the first reply packet,
        // a second reply packet after the marker, and the marker answer.
        let (task, mut server) = run(5000);
        let mut connection = server.connection().await;
        let (auth, sent) = packet_at(&mut connection).await;
        sleep(ms(1000)).await;
        connection.send(&encode(auth.id, RESPONSE, b""));
        connection.send(&encode(auth.id, AUTH_RESPONSE, b""));
        let c = command_id(&mut connection).await;
        sleep(ms(1000)).await;
        connection.send(&encode(c, RESPONSE, b"a"));
        let m = marker_id(&mut connection).await;
        sleep(ms(1000)).await;
        connection.send(&encode(c, RESPONSE, b"b"));
        sleep(ms(1000)).await;
        let mut answer = encode(m, RESPONSE, b"");
        answer.extend(encode(m, RESPONSE, MARKER_TAIL));
        connection.send(&answer);
        let (reply, session) = task.await.unwrap();
        assert_eq!(reply, text("ab"));
        assert_eq!(Instant::now() - sent, ms(4000));
        assert!(session.into_kept().is_some());
    }

    #[tokio::test(start_paused = true)]
    async fn closed_before_any_reply_is_a_timeout() {
        let (task, mut server) = run(5000);
        let mut connection = server.connection().await;
        serve_auth(&mut connection).await;
        let (_, sent) = packet_at(&mut connection).await;
        connection.close();
        let (reply, session) = task.await.unwrap();
        assert_eq!(reply, Err(Error::Timeout));
        assert_eq!(Instant::now(), sent);
        assert!(session.into_kept().is_none());
    }

    #[tokio::test(start_paused = true)]
    async fn changelevel_that_closes_returns_its_reply() {
        let (task, mut server) = run(5000);
        let mut connection = server.connection().await;
        serve_auth(&mut connection).await;
        let c = command_id(&mut connection).await;
        // The marker cannot be sent on the closed connection.
        connection.send(&encode(c, RESPONSE, b""));
        connection.close();
        let (reply, session) = task.await.unwrap();
        assert_eq!(reply, text(""));
        assert!(session.into_kept().is_none());
    }

    #[tokio::test(start_paused = true)]
    async fn closed_after_the_marker_returns_the_reply() {
        let (task, mut server) = run(5000);
        let mut connection = server.connection().await;
        serve_auth(&mut connection).await;
        let c = command_id(&mut connection).await;
        connection.send(&encode(c, RESPONSE, b""));
        marker_id(&mut connection).await;
        connection.close();
        let (reply, session) = task.await.unwrap();
        assert_eq!(reply, text(""));
        assert!(session.into_kept().is_none());
    }

    #[tokio::test(start_paused = true)]
    async fn changelevel_that_goes_silent_returns_its_reply() {
        let (task, mut server) = run(5000);
        let mut connection = server.connection().await;
        serve_auth(&mut connection).await;
        let (command, sent) = packet_at(&mut connection).await;
        connection.send(&encode(command.id, RESPONSE, b""));
        marker_id(&mut connection).await;
        let (reply, session) = task.await.unwrap();
        assert_eq!(reply, text(""));
        assert_eq!(Instant::now() - sent, ms(5000));
        assert!(session.into_kept().is_none());
    }

    #[tokio::test(start_paused = true)]
    async fn mirror_without_tail_is_not_kept() {
        let (task, mut server) = run(5000);
        let mut connection = server.connection().await;
        serve_auth(&mut connection).await;
        let c = command_id(&mut connection).await;
        connection.send(&encode(c, RESPONSE, b"x"));
        let m = marker_id(&mut connection).await;
        connection.send(&encode(m, RESPONSE, b""));
        let mirrored = Instant::now();
        let (reply, session) = task.await.unwrap();
        assert_eq!(reply, text("x"));
        assert_eq!(Instant::now() - mirrored, ms(100));
        assert!(session.into_kept().is_none());
    }

    #[tokio::test(start_paused = true)]
    async fn extra_bytes_after_the_tail_are_not_kept() {
        let (task, mut server) = run(5000);
        let mut connection = server.connection().await;
        serve_auth(&mut connection).await;
        let c = command_id(&mut connection).await;
        connection.send(&encode(c, RESPONSE, b"x"));
        let m = marker_id(&mut connection).await;
        let mut answer = encode(m, RESPONSE, MARKER_TAIL);
        answer.extend(encode(c, RESPONSE, b"late"));
        connection.send(&answer);
        let (reply, session) = task.await.unwrap();
        assert_eq!(reply, text("x"));
        assert!(session.into_kept().is_none());
    }

    #[tokio::test(start_paused = true)]
    async fn rejection_like_text_is_output() {
        let (task, mut server) = run(5000);
        let mut connection = server.connection().await;
        serve_auth(&mut connection).await;
        serve_command(&mut connection, b"Bad Password").await;
        let (reply, session) = task.await.unwrap();
        assert_eq!(reply, text("Bad Password"));
        assert!(session.into_kept().is_some());
    }

    /// Runs a command whose server answers the command packet with a packet of
    /// `kind` and the command id plus `id_offset`.
    async fn answered(kind: i32, id_offset: i32) -> (Result<Reply, Error>, Session) {
        let (task, mut server) = run(5000);
        let mut connection = server.connection().await;
        serve_auth(&mut connection).await;
        let c = command_id(&mut connection).await;
        connection.send(&encode(c + id_offset, kind, b"x"));
        task.await.unwrap()
    }

    #[tokio::test(start_paused = true)]
    async fn unexpected_packets_are_protocol_errors() {
        // No packet has used an id above the command id yet.
        for (name, kind, id_offset) in [
            ("auth response for the command", AUTH_RESPONSE, 0),
            ("unknown id", RESPONSE, 7),
            ("type 4", 4, 0),
        ] {
            let (reply, session) = answered(kind, id_offset).await;
            assert_eq!(reply, Err(Error::Protocol), "{name}");
            assert!(session.into_kept().is_none(), "{name}");
        }

        // An auth response with a wrong id during auth.
        let (task, mut server) = run(5000);
        let mut connection = server.connection().await;
        let auth = packet(&mut connection).await;
        connection.send(&encode(auth.id + 1, AUTH_RESPONSE, b""));
        let (reply, session) = task.await.unwrap();
        assert_eq!(reply, Err(Error::Protocol));
        assert!(connection.try_received().is_none(), "no command sent");
        assert!(session.into_kept().is_none());

        // While the client waits for the marker answer: an auth response under the
        // marker id, and a response value with an unknown id.
        for (name, kind, id_offset) in [
            ("auth response for the marker", AUTH_RESPONSE, 0),
            ("unknown id after the marker", RESPONSE, 7),
        ] {
            let (task, mut server) = run(5000);
            let mut connection = server.connection().await;
            serve_auth(&mut connection).await;
            let c = command_id(&mut connection).await;
            connection.send(&encode(c, RESPONSE, b"x"));
            let m = marker_id(&mut connection).await;
            connection.send(&encode(m + id_offset, kind, b""));
            let (reply, session) = task.await.unwrap();
            assert_eq!(reply, Err(Error::Protocol), "{name}");
            assert!(session.into_kept().is_none(), "{name}");
        }
    }

    /// Runs a Source 1 exchange up to the mirror of the marker, sent with the
    /// reply "x". Returns the task, the connection, the marker id and when the
    /// mirror was sent.
    async fn up_to_the_mirror() -> (Run, Connection, i32, Instant) {
        let (task, mut server) = run(5000);
        let mut connection = server.connection().await;
        serve_auth(&mut connection).await;
        let c = command_id(&mut connection).await;
        connection.send(&encode(c, RESPONSE, b"x"));
        let m = marker_id(&mut connection).await;
        connection.send(&encode(m, RESPONSE, b""));
        (task, connection, m, Instant::now())
    }

    #[tokio::test(start_paused = true)]
    async fn a_slow_tail_within_quiet_is_kept() {
        let (task, connection, m, mirrored) = up_to_the_mirror().await;
        sleep_until(mirrored + ms(60)).await;
        connection.send(&encode(m, RESPONSE, MARKER_TAIL));
        let (reply, session) = task.await.unwrap();
        assert_eq!(reply, text("x"));
        assert_eq!(Instant::now() - mirrored, ms(60));
        assert!(session.into_kept().is_some());
    }

    #[tokio::test(start_paused = true)]
    async fn a_tail_after_quiet_is_not_kept() {
        let (task, connection, m, mirrored) = up_to_the_mirror().await;
        let late = tokio::spawn(async move {
            sleep_until(mirrored + ms(150)).await;
            connection.send(&encode(m, RESPONSE, MARKER_TAIL));
            connection
        });
        let (reply, session) = task.await.unwrap();
        assert_eq!(reply, text("x"));
        assert_eq!(Instant::now() - mirrored, ms(100));
        late.await.unwrap();
        assert!(session.into_kept().is_none());
    }

    #[tokio::test(start_paused = true)]
    async fn the_wait_for_the_tail_ends_at_the_deadline() {
        let start = Instant::now();
        let (task, mut server) = run(5000);
        let mut connection = server.connection().await;
        serve_auth(&mut connection).await;
        let c = command_id(&mut connection).await;
        connection.send(&encode(c, RESPONSE, b"x"));
        let m = marker_id(&mut connection).await;
        // The mirror comes 50 ms before the deadline, so less than `QUIET` is left.
        sleep_until(start + ms(4950)).await;
        connection.send(&encode(m, RESPONSE, b""));
        let (reply, session) = task.await.unwrap();
        assert_eq!(reply, text("x"));
        assert_eq!(Instant::now() - start, ms(5000));
        assert!(session.into_kept().is_none());
    }

    #[tokio::test(start_paused = true)]
    async fn only_the_tail_keeps_the_session() {
        // The command id is the one below the marker id.
        for (name, kind, id_offset, body) in [
            ("tail under the command id", RESPONSE, -1, MARKER_TAIL),
            ("tail under an unknown id", RESPONSE, 7, MARKER_TAIL),
            ("output under the command id", RESPONSE, -1, &b"late"[..]),
            ("other body under the marker id", RESPONSE, 0, b"late"),
            ("auth response", AUTH_RESPONSE, 0, MARKER_TAIL),
        ] {
            let (task, connection, m, _) = up_to_the_mirror().await;
            connection.send(&encode(m + id_offset, kind, body));
            let (reply, session) = task.await.unwrap();
            assert_eq!(reply, text("x"), "{name}");
            assert!(session.into_kept().is_none(), "{name}");
        }

        let (task, connection, _, _) = up_to_the_mirror().await;
        connection.close();
        let (reply, session) = task.await.unwrap();
        assert_eq!(reply, text("x"), "close");
        assert!(session.into_kept().is_none(), "close");
    }

    #[tokio::test(start_paused = true)]
    async fn a_broken_tail_keeps_the_reply() {
        let (task, connection, _, _) = up_to_the_mirror().await;
        // Size 9 is below the smallest packet, so the decoder cannot go on.
        connection.send(&9i32.to_le_bytes());
        let (reply, session) = task.await.unwrap();
        assert_eq!(reply, text("x"));
        assert!(session.into_kept().is_none());
    }

    #[tokio::test(start_paused = true)]
    async fn an_oversized_reply_is_a_protocol_error() {
        let (task, mut server) = run(5000);
        let mut connection = server.connection().await;
        serve_auth(&mut connection).await;
        let c = command_id(&mut connection).await;
        connection.send(&encode(c, RESPONSE, &vec![b'x'; 1 << 20]));
        marker_id(&mut connection).await;
        connection.send(&encode(c, RESPONSE, b"y"));
        let (reply, session) = task.await.unwrap();
        assert_eq!(reply, Err(Error::Protocol));
        assert!(session.into_kept().is_none());
    }

    #[tokio::test(start_paused = true)]
    async fn a_reply_of_exactly_1_mib_is_text() {
        let (task, mut server) = run(5000);
        let mut connection = server.connection().await;
        serve_auth(&mut connection).await;
        let c = command_id(&mut connection).await;
        connection.send(&encode(c, RESPONSE, &vec![b'x'; (1 << 20) - 1]));
        let m = marker_id(&mut connection).await;
        connection.send(&encode(c, RESPONSE, b"x"));
        connection.send(&encode(m, RESPONSE, MARKER_TAIL));
        let (reply, _) = task.await.unwrap();
        assert_eq!(reply, Ok(Reply::Text("x".repeat(1 << 20))));
    }

    #[tokio::test(start_paused = true)]
    async fn open_reuses_an_idle_session() {
        let (network, mut server) = fake();
        let (kept, mut connection) = first_exchange(&network, &mut server).await;
        let task = run_on(&network, Some(kept), 5000);
        serve_command(&mut connection, b"y").await;
        assert_eq!(task.await.unwrap().0, text("y"));
        assert!(server.try_connection().is_none(), "no new connection");
    }

    #[tokio::test(start_paused = true)]
    async fn a_timeout_on_a_kept_session_is_not_kept() {
        let (network, mut server) = fake();
        let (kept, mut connection) = first_exchange(&network, &mut server).await;
        let task = run_on(&network, Some(kept), 5000);
        // The server reads the second command and never answers it.
        command_id(&mut connection).await;
        let (reply, session) = task.await.unwrap();
        assert_eq!(reply, Err(Error::Timeout));
        assert!(session.into_kept().is_none());
    }

    #[tokio::test(start_paused = true)]
    async fn open_replaces_a_closed_session() {
        let (network, mut server) = fake();
        let (kept, connection) = first_exchange(&network, &mut server).await;
        connection.close();
        let task = run_on(&network, Some(kept), 5000);
        let mut connection = server.connection().await;
        serve_auth(&mut connection).await;
        serve_command(&mut connection, b"y").await;
        assert_eq!(task.await.unwrap().0, text("y"));
    }

    #[tokio::test(start_paused = true)]
    async fn open_replaces_a_session_with_unread_bytes() {
        let (network, mut server) = fake();
        let (kept, old) = first_exchange(&network, &mut server).await;
        old.send(&encode(99, RESPONSE, b"late"));
        let task = run_on(&network, Some(kept), 5000);
        let mut connection = server.connection().await;
        serve_auth(&mut connection).await;
        serve_command(&mut connection, b"y").await;
        assert_eq!(task.await.unwrap().0, text("y"));
        assert!(old.is_closed(), "the replaced session is dropped");
    }

    /// A Source split fragment: `number`, from 0, of `total` fragments of reply `id`.
    fn fragment(id: i32, total: u8, number: u8, payload: &[u8]) -> Vec<u8> {
        let mut out = b"\xfe\xff\xff\xff".to_vec();
        out.extend_from_slice(&id.to_le_bytes());
        out.extend_from_slice(&[total, number]);
        out.extend_from_slice(&1248i16.to_le_bytes());
        out.extend_from_slice(payload);
        out
    }

    /// An info reply of a CS:GO server with 10 slots.
    fn csgo_info() -> Vec<u8> {
        [
            &b"\xff\xff\xff\xffI\x11"[..],
            b"Office League\0",
            b"de_inferno\0",
            b"csgo\0",
            b"Counter-Strike: Global Offensive\0",
            b"\xda\x02",
            b"\x00\x0a\x00dl\x00\x01",
            b"1.38.8.1\0",
        ]
        .concat()
    }

    /// A players reply with these names and scores.
    fn players_reply(entries: &[(&str, i32)]) -> Vec<u8> {
        let mut out = b"\xff\xff\xff\xffD".to_vec();
        out.push(entries.len() as u8);
        for (index, (name, score)) in entries.iter().enumerate() {
            out.push(index as u8);
            out.extend_from_slice(name.as_bytes());
            out.push(0);
            out.extend_from_slice(&score.to_le_bytes());
            out.extend_from_slice(&1.5f32.to_le_bytes());
        }
        out
    }

    /// Runs one status query with the Source status wait of 2 s on a fake server.
    fn run_status() -> (JoinHandle<Result<Status, Error>>, FakeServer) {
        let (network, server) = fake();
        let task =
            tokio::spawn(async move { status(network.open("h", 27015).await?, ms(2000)).await });
        (task, server)
    }

    /// Answers the info request with `info_reply` and returns the players request.
    async fn answer_info(server: &mut FakeServer, info_reply: &[u8]) -> fake::Request {
        server.request().await.reply(info_reply);
        let request = server.request().await;
        assert_eq!(request.bytes, a2s::players_request(None));
        request
    }

    /// The names and scores of the players of a status query whose players reply holds `entries`.
    async fn players_left(entries: &[(&str, i32)]) -> Vec<(String, Option<i32>)> {
        let (task, mut server) = run_status();
        answer_info(&mut server, &csgo_info())
            .await
            .reply(&players_reply(entries));
        let status = task.await.unwrap().unwrap();
        assert_eq!(status.max_players, Some(10));
        status
            .players
            .into_iter()
            .map(|p| (p.name, p.score))
            .collect()
    }

    #[tokio::test(start_paused = true)]
    async fn status_round_trip() {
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

    /// Runs a status query whose players reply comes as two fragments of reply `id`,
    /// the second one first. `payload` is what the fragments carry, cut after 10 bytes.
    async fn split_players(id: i32, payload: &[u8]) -> Result<Status, Error> {
        let (task, mut server) = run_status();
        let request = answer_info(&mut server, &info()).await;
        let (head, tail) = payload.split_at(10);
        request.reply(&fragment(id, 2, 1, tail));
        request.reply(&fragment(id, 2, 0, head));
        task.await.unwrap()
    }

    #[tokio::test(start_paused = true)]
    async fn split_players_reply() {
        assert_lan_party(split_players(7, &players()).await.unwrap());
    }

    #[tokio::test(start_paused = true)]
    async fn split_players_reply_with_the_compression_bit() {
        let id = 0x8000_0007u32 as i32;
        assert_lan_party(split_players(id, &players()).await.unwrap());
    }

    #[tokio::test(start_paused = true)]
    async fn split_players_reply_without_the_inner_header() {
        assert_lan_party(split_players(7, &players()[4..]).await.unwrap());
    }

    #[tokio::test(start_paused = true)]
    async fn compressed_reply_is_a_protocol_error() {
        let id = 0x8000_0007u32 as i32;
        let bzip2 = b"\x40\0\0\0\x01\x02\x03\x04BZh91AY&SY";
        assert_eq!(split_players(id, bzip2).await, Err(Error::Protocol));
    }

    #[tokio::test(start_paused = true)]
    async fn banned_address_is_auth() {
        let (task, mut server) = run_status();
        server
            .request()
            .await
            .reply(b"\xff\xff\xff\xfflBanned by server\n\0");
        assert_eq!(task.await.unwrap(), Err(Error::Auth));
        assert!(server.try_request().is_none());
    }

    #[tokio::test(start_paused = true)]
    async fn csgo_max_players_entry_is_removed() {
        assert_eq!(players_left(&[("Max Players", 10)]).await, []);
    }

    #[tokio::test(start_paused = true)]
    async fn a_player_called_max_players_is_kept() {
        assert_eq!(
            players_left(&[("Max Players", 3)]).await,
            [("Max Players".into(), Some(3))]
        );
        assert_eq!(
            players_left(&[("Sarge", 10)]).await,
            [("Sarge".into(), Some(10))]
        );
        assert_eq!(
            players_left(&[("Max Players", 10), ("Sarge", 7)]).await,
            [("Max Players".into(), Some(10)), ("Sarge".into(), Some(7))]
        );
    }

    #[tokio::test(start_paused = true)]
    async fn four_slow_round_trips_fit() {
        let (task, mut server) = run_status();
        for reply in [CH.to_vec(), info(), CH.to_vec(), players()] {
            let request = server.request().await;
            sleep_until(request.at + ms(450)).await;
            request.reply(&reply);
        }
        assert_lan_party(task.await.unwrap().unwrap());
    }

    #[tokio::test(start_paused = true)]
    async fn unanswered_players_query_gives_an_empty_list() {
        let (task, mut server) = run_status();
        let first = server.request().await;
        first.reply(&info());
        server.request().await;
        let status = task.await.unwrap().unwrap();
        assert_eq!(Instant::now() - first.at, ms(2000));
        assert_eq!(status.name.as_deref(), Some("LAN Party #1"));
        assert_eq!(status.map.as_deref(), Some("de_dust2"));
        assert_eq!(status.max_players, Some(16));
        assert!(status.players.is_empty());
    }

    #[tokio::test(start_paused = true)]
    async fn unanswered_info_query_times_out() {
        let (task, mut server) = run_status();
        let first = server.request().await;
        assert_eq!(task.await.unwrap(), Err(Error::Timeout));
        assert_eq!(Instant::now() - first.at, ms(2000));
        assert!(server.try_request().is_none());
    }

    #[tokio::test(start_paused = true)]
    async fn malformed_players_reply_is_still_a_protocol_error() {
        let (task, mut server) = run_status();
        answer_info(&mut server, &info())
            .await
            .reply(b"\xff\xff\xff\xffD");
        assert_eq!(task.await.unwrap(), Err(Error::Protocol));
    }
}
