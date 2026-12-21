/*
 * Copyright 2026 Ronny Trommer <ronny@no42.org>
 * SPDX-License-Identifier: MIT
 */

//! Tests of the session task, on the fake network with paused time.

use super::*;
use crate::battleye::fixtures::*;
use crate::battleye::packet;
use crate::net::fake::{self, FakeServer, fake};
use tokio::task::JoinHandle;
use tokio::time::{sleep, sleep_until, timeout};

const HOUR: Duration = Duration::from_secs(3600);

fn ms(n: u64) -> Duration {
    Duration::from_millis(n)
}

fn secs(n: u64) -> Duration {
    Duration::from_secs(n)
}

/// A session with `password` on a new fake network, for 10.0.0.5:2306.
fn session(password: &str) -> (Arc<Session>, FakeServer) {
    let (network, server) = fake();
    let session = Session::new(network, "10.0.0.5", 2306, password);
    (Arc::new(session), server)
}

/// A session with the password `test`, logged in now, without a command.
async fn up() -> (Arc<Session>, FakeServer, fake::Request) {
    let (session, mut server) = session("test");
    drop(session.link());
    let socket = accept_login(&mut server).await;
    (session, server, socket)
}

/// Runs `command` on a link of its own, in a task.
fn run(session: &Session, command: &str, deadline: Duration) -> JoinHandle<Result<Reply, Error>> {
    let mut link = session.link();
    let request = Request::command_only(command);
    tokio::spawn(async move { link.command(request, deadline).await })
}

/// Runs `players`, checks that its packet carries `seq`, and answers `OK` on `socket`.
/// The answer reaches the command only if it was sent from `socket`.
async fn players(session: &Session, server: &mut FakeServer, socket: &fake::Request, seq: u8) {
    let call = run(session, "players", secs(5));
    assert_eq!(
        server.request().await.bytes,
        packet::command(seq, b"players")
    );
    assert!(socket.reply(&reply(seq, b"OK")));
    assert_eq!(call.await.unwrap(), text("OK"));
}

fn text(s: &str) -> Result<Reply, Error> {
    Ok(Reply::Text(s.into()))
}

fn line(s: &str) -> Option<Event> {
    Some(Event::Line(s.into()))
}

/// The next event. Fails the test after an hour without one.
async fn next(events: &mut Events) -> Option<Event> {
    timeout(HOUR, events.next())
        .await
        .expect("an event within an hour")
}

/// Whether no event comes within a second.
async fn quiet(events: &mut Events) -> bool {
    timeout(secs(1), events.next()).await.is_err()
}

/// Takes the second login packet of the attempt that sent `first`. An attempt
/// without an answer sends it a second after the first.
async fn login_again(server: &mut FakeServer, first: &fake::Request) {
    let again = server.request().await;
    assert_eq!(
        (again.bytes.as_slice(), again.at - first.at),
        (&LOGIN_TEST[..], secs(1))
    );
}

// Login and commands.

#[tokio::test(start_paused = true)]
async fn ready_waits_for_the_scheduled_attempt() {
    let (session, mut server) = session("test");
    let mut link = session.link();
    let first = server.request().await;
    assert_eq!(first.bytes, LOGIN_TEST);
    login_again(&mut server, &first).await;
    // The first attempt fails at 2 s. The next one is due at 5 s.
    sleep(secs(2)).await;
    let ready = async {
        assert_eq!(link.ready().await, Ok(()));
        Instant::now()
    };
    let (ready_at, again) = tokio::join!(ready, accept_login(&mut server));
    assert_eq!(again.at - first.at, secs(5), "no attempt of its own");
    assert_eq!(ready_at, again.at);
}

#[tokio::test(start_paused = true)]
async fn ready_returns_once_the_password_is_refused() {
    let start = Instant::now();
    let (session, mut server) = session("test");
    let mut link = session.link();
    let ready = async {
        assert_eq!(link.ready().await, Ok(()));
        Instant::now()
    };
    let (ready_at, _) = tokio::join!(ready, async {
        let login = server.request().await;
        sleep(secs(1)).await;
        assert!(login.reply(&LOGIN_REFUSED));
    });
    assert_eq!(ready_at - start, secs(1));
}

#[tokio::test(start_paused = true)]
async fn a_dropped_wait_leaves_nothing_behind() {
    let (session, mut server) = session("test");
    let mut link = session.link();
    let first = server.request().await;
    assert_eq!(first.bytes, LOGIN_TEST);
    assert!(timeout(secs(1), link.ready()).await.is_err());
    login_again(&mut server, &first).await;
    drop(link);
    drop(session);
    // A task still serving the wait would log in again at 5 s.
    sleep(HOUR).await;
    assert!(server.try_request().is_none());
}

#[tokio::test(start_paused = true)]
async fn a_local_error_fails_ready_at_once() {
    let (session, mut server) = session("test");
    server.fail_next_open();
    let start = Instant::now();
    let mut link = session.link();
    let denied = Ok(Err(Error::Io(std::io::ErrorKind::PermissionDenied)));
    assert_eq!(timeout(HOUR, link.ready()).await, denied);
    assert_eq!(start.elapsed(), Duration::ZERO);
    // A later wait neither waits for the attempt at 5 s nor starts one.
    sleep_until(start + secs(1)).await;
    assert_eq!(timeout(HOUR, link.ready()).await, denied);
    assert_eq!(start.elapsed(), secs(1));
    assert!(server.try_request().is_none(), "no login packet");
}

#[tokio::test(start_paused = true)]
async fn the_next_attempt_clears_a_local_error() {
    let (session, mut server) = session("test");
    server.fail_next_open();
    let start = Instant::now();
    let mut link = session.link();
    let first = timeout(HOUR, link.ready()).await;
    assert!(matches!(first, Ok(Err(Error::Io(_)))), "{first:?}");
    let socket = accept_login(&mut server).await;
    assert_eq!(socket.at - start, secs(5));
    assert_eq!(link.ready().await, Ok(()));
    assert_eq!(start.elapsed(), secs(5));
    players(&session, &mut server, &socket, 0).await;
}

#[tokio::test(start_paused = true)]
async fn the_first_command_logs_in_and_runs() {
    let (session, mut server) = session("test");
    let call = run(&session, "players", secs(5));
    let socket = accept_login(&mut server).await;
    assert_eq!(server.request().await.bytes, COMMAND_PLAYERS_0);
    assert!(socket.reply(&REPLY_OK_0));
    assert_eq!(call.await.unwrap(), text("OK"));
}

#[tokio::test(start_paused = true)]
async fn later_commands_count_up_on_the_same_session() {
    let (session, mut server, socket) = up().await;
    for seq in 0..3 {
        players(&session, &mut server, &socket, seq).await;
    }
    sleep(secs(1)).await;
    assert!(server.try_request().is_none(), "one login packet in all");
}

#[tokio::test(start_paused = true)]
async fn the_number_wraps_after_255() {
    let (session, mut server, socket) = up().await;
    for seq in (0..=255).chain([0]) {
        players(&session, &mut server, &socket, seq).await;
    }
}

#[tokio::test(start_paused = true)]
async fn an_empty_answer_is_empty_text() {
    let (session, mut server, socket) = up().await;
    let call = run(&session, "players", secs(5));
    server.request().await;
    socket.reply(&reply(0, b""));
    assert_eq!(call.await.unwrap(), text(""));
}

#[tokio::test(start_paused = true)]
async fn text_is_decoded_as_utf8_after_joining() {
    let (session, mut server, socket) = up().await;
    // The cut falls between the two bytes of the `ü`.
    let (head, tail) = "gr\u{fc}\u{df}e".as_bytes().split_at(3);
    let call = run(&session, "players", secs(5));
    server.request().await;
    socket.reply(&part(0, 2, 0, head));
    socket.reply(&part(0, 2, 1, tail));
    assert_eq!(call.await.unwrap(), text("gr\u{fc}\u{df}e"));

    let call = run(&session, "players", secs(5));
    server.request().await;
    socket.reply(&reply(1, b"\xff"));
    assert_eq!(call.await.unwrap(), text("\u{fffd}"));
}

#[tokio::test(start_paused = true)]
async fn a_split_answer_is_joined() {
    let (session, mut server, socket) = up().await;
    let call = run(&session, "players", secs(5));
    server.request().await;
    socket.reply(&PART_0_OF_2);
    socket.reply(&PART_1_OF_2);
    assert_eq!(call.await.unwrap(), text("abcdef"));

    let call = run(&session, "players", secs(5));
    server.request().await;
    socket.reply(&part(1, 2, 1, b"def"));
    socket.reply(&part(1, 2, 0, b"abc"));
    assert_eq!(call.await.unwrap(), text("abcdef"));
}

#[tokio::test(start_paused = true)]
async fn a_repeated_part_is_ignored() {
    let (session, mut server, socket) = up().await;
    let call = run(&session, "players", secs(5));
    server.request().await;
    socket.reply(&part(0, 3, 0, b"a"));
    socket.reply(&part(0, 3, 0, b"X"));
    socket.reply(&part(0, 3, 1, b"b"));
    socket.reply(&part(0, 3, 2, b"c"));
    assert_eq!(call.await.unwrap(), text("abc"));
}

#[tokio::test(start_paused = true)]
async fn slow_parts_are_awaited() {
    let (session, mut server, socket) = up().await;
    let call = run(&session, "players", secs(5));
    server.request().await;
    for index in 0..10 {
        sleep(ms(33)).await;
        socket.reply(&part(0, 10, index, format!("p{index}").as_bytes()));
    }
    assert_eq!(call.await.unwrap(), text("p0p1p2p3p4p5p6p7p8p9"));
}

#[tokio::test(start_paused = true)]
async fn a_missing_part_at_the_deadline_is_a_timeout() {
    let (session, mut server, socket) = up().await;
    let start = Instant::now();
    let call = run(&session, "players", secs(5));
    server.request().await;
    socket.reply(&part(0, 2, 0, b"a"));
    assert_eq!(call.await.unwrap(), Err(Error::Timeout));
    assert_eq!(start.elapsed(), secs(5));
}

#[tokio::test(start_paused = true)]
async fn an_answer_with_another_number_is_dropped() {
    let (session, mut server, socket) = up().await;
    players(&session, &mut server, &socket, 0).await;
    let call = run(&session, "players", secs(5));
    server.request().await;
    socket.reply(&reply(0, b"late"));
    socket.reply(&reply(1, b"right"));
    assert_eq!(call.await.unwrap(), text("right"));
}

#[tokio::test(start_paused = true)]
async fn a_broken_datagram_is_dropped() {
    let (session, mut server, socket) = up().await;
    let call = run(&session, "players", secs(5));
    server.request().await;
    let mut bad_crc = REPLY_OK_0;
    bad_crc[3] ^= 1;
    socket.reply(b"garbage");
    socket.reply(&bad_crc);
    socket.reply(&REPLY_OK_0);
    assert_eq!(call.await.unwrap(), text("OK"));
}

#[tokio::test(start_paused = true)]
async fn a_late_login_answer_is_dropped() {
    let (session, mut server, socket) = up().await;
    let call = run(&session, "players", secs(5));
    server.request().await;
    socket.reply(&LOGIN_ACCEPTED);
    socket.reply(&REPLY_OK_0);
    assert_eq!(call.await.unwrap(), text("OK"));
}

#[tokio::test(start_paused = true)]
async fn impossible_part_data_fails_the_command() {
    let (session, mut server, socket) = up().await;
    let call = run(&session, "players", secs(5));
    server.request().await;
    socket.reply(&part(0, 0, 0, b"x"));
    assert_eq!(call.await.unwrap(), Err(Error::Protocol));
    let again = accept_login(&mut server).await;
    assert!(!socket.reply(b"x"), "the old socket is closed");
    players(&session, &mut server, &again, 0).await;
}

#[tokio::test(start_paused = true)]
async fn a_refused_login_gives_bad_password() {
    let (session, mut server) = session("test");
    let call = run(&session, "players", secs(5));
    let login = server.request().await;
    assert_eq!(login.bytes, LOGIN_TEST);
    login.reply(&LOGIN_REFUSED);
    assert_eq!(call.await.unwrap(), Ok(Reply::BadPassword));
    sleep(secs(1)).await;
    assert!(server.try_request().is_none(), "no command packet");
}

#[tokio::test(start_paused = true)]
async fn after_a_refusal_nothing_is_sent_again() {
    let (session, mut server) = session("test");
    let call = run(&session, "players", secs(5));
    server.request().await.reply(&LOGIN_REFUSED);
    assert_eq!(call.await.unwrap(), Ok(Reply::BadPassword));
    let start = Instant::now();
    let call = run(&session, "players", secs(5));
    assert_eq!(call.await.unwrap(), Ok(Reply::BadPassword));
    assert_eq!(start.elapsed(), Duration::ZERO);
    sleep(HOUR).await;
    assert!(server.try_request().is_none());
}

#[tokio::test(start_paused = true)]
async fn a_silent_login_is_a_timeout_and_the_command_stays_unsent() {
    let (session, mut server) = session("test");
    let start = Instant::now();
    let call = run(&session, "players", secs(4));
    let first = server.request().await;
    assert_eq!(first.bytes, LOGIN_TEST);
    login_again(&mut server, &first).await;
    assert_eq!(call.await.unwrap(), Err(Error::Timeout));
    assert_eq!(start.elapsed(), secs(4));
    assert!(server.try_request().is_none(), "no command packet");
}

#[tokio::test(start_paused = true)]
async fn a_short_deadline_bounds_the_login() {
    let (session, mut server) = session("test");
    let start = Instant::now();
    let call = run(&session, "players", ms(500));
    server.request().await;
    assert_eq!(call.await.unwrap(), Err(Error::Timeout));
    assert_eq!(start.elapsed(), ms(500));
}

#[tokio::test(start_paused = true)]
async fn a_command_does_not_start_an_extra_login() {
    let (session, mut server) = session("test");
    let start = Instant::now();
    let a = run(&session, "players", secs(1));
    let first = server.request().await;
    assert_eq!(
        (first.bytes.as_slice(), first.at - start),
        (&LOGIN_TEST[..], Duration::ZERO)
    );
    assert_eq!(a.await.unwrap(), Err(Error::Timeout));
    login_again(&mut server, &first).await;

    sleep_until(start + secs(3)).await;
    let b = run(&session, "players", secs(5));
    let second = server.request().await;
    assert_eq!(
        (second.bytes.as_slice(), second.at - start),
        (&LOGIN_TEST[..], secs(5))
    );
    assert!(second.reply(&LOGIN_ACCEPTED));
    let command = server.request().await;
    assert_eq!(
        (command.bytes.as_slice(), command.at - start),
        (&COMMAND_PLAYERS_0[..], secs(5))
    );
    second.reply(&REPLY_OK_0);
    assert_eq!(b.await.unwrap(), text("OK"));
}

#[tokio::test(start_paused = true)]
async fn a_command_whose_deadline_passed_during_a_login_is_not_sent() {
    let (session, mut server) = session("test");
    let start = Instant::now();
    let call = run(&session, "kick 3", ms(500));
    let socket = server.request().await;
    assert_eq!(call.await.unwrap(), Err(Error::Timeout));
    assert_eq!(start.elapsed(), ms(500));
    sleep_until(start + secs(1)).await;
    assert!(socket.reply(&LOGIN_ACCEPTED));
    sleep(secs(1)).await;
    assert!(server.try_request().is_none(), "kick 3 is never sent");
    players(&session, &mut server, &socket, 0).await;
}

#[tokio::test(start_paused = true)]
async fn a_command_at_its_deadline_is_not_sent() {
    let (session, mut server) = session("test");
    let start = Instant::now();
    let call = run(&session, "kick 3", ms(500));
    let socket = server.request().await;
    sleep_until(start + ms(500)).await;
    assert!(socket.reply(&LOGIN_ACCEPTED));
    assert_eq!(call.await.unwrap(), Err(Error::Timeout));
    sleep(secs(1)).await;
    assert!(server.try_request().is_none(), "kick 3 is never sent");
    players(&session, &mut server, &socket, 0).await;
}

#[tokio::test(start_paused = true)]
async fn a_command_the_task_reaches_at_its_deadline_is_not_sent() {
    // On a multi-thread runtime the task can reach a command at its deadline before
    // the caller's own timeout has dropped the answer channel. The test drives the
    // task by hand to keep that channel open.
    let (session, mut server) = session("test");
    let mut task = session.task.lock().unwrap().take().unwrap();
    let (_, socket) = tokio::join!(task.log_in(), accept_login(&mut server));
    let (done, mut answer) = oneshot::channel();
    let late = Command {
        text: b"kick 3".to_vec(),
        by: Instant::now(),
        done,
    };
    task.serve(Job::Command(late)).await;
    assert!(server.try_request().is_none(), "kick 3 is never sent");
    assert!(answer.try_recv().is_err(), "the job is dropped unanswered");
    // The session is still up and the number was not used.
    let (done, answer) = oneshot::channel();
    let next = Command {
        text: b"players".to_vec(),
        by: Instant::now() + secs(5),
        done,
    };
    tokio::join!(task.serve(Job::Command(next)), async {
        assert_eq!(server.request().await.bytes, COMMAND_PLAYERS_0);
        assert!(socket.reply(&REPLY_OK_0));
    });
    assert_eq!(answer.await.unwrap(), text("OK"));
}

#[tokio::test(start_paused = true)]
async fn a_command_whose_deadline_is_the_next_attempt_is_not_sent() {
    let (session, mut server) = session("test");
    let start = Instant::now();
    drop(session.link());
    let first = server.request().await;
    login_again(&mut server, &first).await;
    sleep_until(start + secs(3)).await;
    // The next attempt is at 5 s, the instant of this deadline.
    let call = run(&session, "kick 3", secs(2));
    assert_eq!(call.await.unwrap(), Err(Error::Timeout));
    assert_eq!(start.elapsed(), secs(5));
    let socket = accept_login(&mut server).await;
    assert_eq!(socket.at - start, secs(5));
    sleep(secs(1)).await;
    assert!(server.try_request().is_none(), "kick 3 is never sent");
    players(&session, &mut server, &socket, 0).await;
}

#[tokio::test(start_paused = true)]
async fn a_slow_name_lookup_is_bounded() {
    let (session, mut server) = session("test");
    server.set_open_delay(secs(30));
    let start = Instant::now();
    let call = run(&session, "players", secs(5));
    assert_eq!(call.await.unwrap(), Err(Error::Timeout));
    assert_eq!(start.elapsed(), secs(5));
    assert!(server.try_request().is_none(), "no socket was opened");
    server.set_open_delay(Duration::ZERO);
    let socket = accept_login(&mut server).await;
    players(&session, &mut server, &socket, 0).await;
}

#[tokio::test(start_paused = true)]
async fn a_name_that_does_not_resolve_is_a_timeout_until_it_does() {
    let (session, mut server) = session("test");
    server.set_unresolved(true);
    let start = Instant::now();
    let call = run(&session, "players", secs(5));
    assert_eq!(call.await.unwrap(), Err(Error::Timeout));
    assert_eq!(start.elapsed(), secs(5));
    assert!(server.try_request().is_none(), "no socket was opened");
    server.set_unresolved(false);
    let socket = accept_login(&mut server).await;
    players(&session, &mut server, &socket, 0).await;
}

#[tokio::test(start_paused = true)]
async fn a_slow_login_answer_still_counts() {
    // Accepted at 1.9 s: the command goes out, and an answer 3 s later is in time.
    {
        let (session, mut server) = session("test");
        let start = Instant::now();
        let call = run(&session, "players", secs(5));
        let socket = server.request().await;
        login_again(&mut server, &socket).await;
        sleep_until(start + ms(1900)).await;
        assert!(socket.reply(&LOGIN_ACCEPTED));
        let command = server.request().await;
        assert_eq!(command.at - start, ms(1900));
        sleep(secs(3)).await;
        socket.reply(&REPLY_OK_0);
        assert_eq!(call.await.unwrap(), text("OK"));
    }
    // An answer 3.2 s after the command is past the deadline of the call.
    {
        let (session, mut server) = session("test");
        let start = Instant::now();
        let call = run(&session, "players", secs(5));
        let socket = server.request().await;
        login_again(&mut server, &socket).await;
        sleep_until(start + ms(1900)).await;
        assert!(socket.reply(&LOGIN_ACCEPTED));
        server.request().await;
        assert_eq!(call.await.unwrap(), Err(Error::Timeout));
        assert_eq!(start.elapsed(), secs(5));
        sleep_until(start + ms(5100)).await;
        assert!(!socket.reply(&REPLY_OK_0), "the session ended");
    }
    // Accepted at 2.1 s: the attempt is over and its socket closed.
    {
        let (session, mut server) = session("test");
        let start = Instant::now();
        let _call = run(&session, "players", secs(5));
        let socket = server.request().await;
        sleep_until(start + ms(2100)).await;
        assert!(!socket.reply(&LOGIN_ACCEPTED));
    }
}

#[tokio::test(start_paused = true)]
async fn a_lost_login_packet_costs_a_second() {
    let (session, mut server) = session("test");
    let start = Instant::now();
    let call = run(&session, "players", secs(5));
    let lost = server.request().await;
    assert_eq!(lost.bytes, LOGIN_TEST);
    let again = server.request().await;
    assert_eq!(
        (again.bytes.as_slice(), again.at - start),
        (&LOGIN_TEST[..], secs(1))
    );
    assert!(again.reply(&LOGIN_ACCEPTED));
    let command = server.request().await;
    assert_eq!(
        (command.bytes.as_slice(), command.at - start),
        (&COMMAND_PLAYERS_0[..], secs(1))
    );
    again.reply(&REPLY_OK_0);
    assert_eq!(call.await.unwrap(), text("OK"));
}

#[tokio::test(start_paused = true)]
async fn login_attempts_repeat_five_seconds_apart() {
    let (session, mut server) = session("test");
    let start = Instant::now();
    let _call = run(&session, "players", secs(5));
    let mut logins = Vec::new();
    for n in 0..3 {
        let login = server.request().await;
        assert_eq!(
            (login.bytes.as_slice(), login.at - start),
            (&LOGIN_TEST[..], secs(5 * n))
        );
        login_again(&mut server, &login).await;
        logins.push(login);
    }
    for old in &logins[..2] {
        assert!(!old.reply(b"x"), "an earlier socket is closed");
    }
}

#[tokio::test(start_paused = true)]
async fn a_command_during_a_login_attempt_uses_that_session() {
    let (session, mut server) = session("test");
    let mut events = session.events();
    let reader = tokio::spawn(async move { events.next().await });
    let start = Instant::now();
    let socket = server.request().await;
    assert_eq!(socket.bytes, LOGIN_TEST);
    sleep_until(start + ms(300)).await;
    let call = run(&session, "players", secs(5));
    sleep_until(start + ms(800)).await;
    assert!(socket.reply(&LOGIN_ACCEPTED));
    let command = server.request().await;
    assert_eq!(command.bytes, COMMAND_PLAYERS_0, "one login packet in all");
    socket.reply(&REPLY_OK_0);
    assert_eq!(call.await.unwrap(), text("OK"));
    reader.abort();
}

#[tokio::test(start_paused = true)]
async fn an_unusable_password_sends_nothing_and_ends_streams() {
    for password in ["", &"p".repeat(33), "a\nb"] {
        let (session, mut server) = session(password);
        let mut events = session.events();
        let start = Instant::now();
        assert_eq!(next(&mut events).await, None, "{password:?}");
        assert_eq!(start.elapsed(), Duration::ZERO);
        sleep(HOUR).await;
        assert!(server.try_request().is_none(), "{password:?}");
    }
}

#[tokio::test(start_paused = true)]
async fn messages_before_the_login_answer_are_acknowledged() {
    let (session, mut server) = session("test");
    let mut events = session.events();
    let call = run(&session, "players", secs(5));
    let socket = server.request().await;
    socket.reply(&message(0, "x"));
    assert_eq!(server.request().await.bytes, ACK_0);
    assert_eq!(next(&mut events).await, line("x"));
    socket.reply(&LOGIN_ACCEPTED);
    assert_eq!(server.request().await.bytes, COMMAND_PLAYERS_0);
    socket.reply(&REPLY_OK_0);
    assert_eq!(call.await.unwrap(), text("OK"));
}

// Lost answers and lost sessions.

#[tokio::test(start_paused = true)]
async fn a_command_without_an_answer_ends_the_session() {
    let (session, mut server, socket) = up().await;
    let start = Instant::now();
    let call = run(&session, "kick 3", secs(5));
    assert_eq!(server.request().await.bytes, packet::command(0, b"kick 3"));
    assert_eq!(call.await.unwrap(), Err(Error::Timeout));
    assert_eq!(start.elapsed(), secs(5));
    // The next datagram is the login, so the command went out once.
    let again = server.request().await;
    assert_eq!(
        (again.bytes.as_slice(), again.at - start),
        (&LOGIN_TEST[..], secs(5))
    );
    assert!(!socket.reply(b"x"), "the old socket is closed");
    assert!(again.reply(&LOGIN_ACCEPTED));
    players(&session, &mut server, &again, 0).await;
}

#[tokio::test(start_paused = true)]
async fn a_restarted_server_costs_one_command() {
    let (session, mut server, socket) = up().await;
    players(&session, &mut server, &socket, 0).await;
    players(&session, &mut server, &socket, 1).await;
    let third = run(&session, "players", secs(5));
    assert_eq!(server.request().await.bytes, packet::command(2, b"players"));
    assert_eq!(third.await.unwrap(), Err(Error::Timeout));
    let again = accept_login(&mut server).await;
    players(&session, &mut server, &again, 0).await;
    sleep(secs(1)).await;
    assert!(server.try_request().is_none(), "the fourth is sent once");
}

#[tokio::test(start_paused = true)]
async fn the_task_logs_in_again_without_a_command() {
    let (_session, mut server, _socket) = up().await;
    let start = Instant::now();
    for at in [30, 32, 34] {
        let sent = server.request().await;
        assert_eq!(
            (sent.bytes.as_slice(), sent.at - start),
            (&KEEPALIVE_0[..], secs(at))
        );
    }
    for at in [36, 41, 46] {
        let sent = server.request().await;
        assert_eq!(
            (sent.bytes.as_slice(), sent.at - start),
            (&LOGIN_TEST[..], secs(at))
        );
        login_again(&mut server, &sent).await;
    }
}

#[tokio::test(start_paused = true)]
async fn a_refusal_of_the_tasks_own_login_latches() {
    let (session, mut server, _socket) = up().await;
    for _ in 0..3 {
        assert_eq!(server.request().await.bytes, KEEPALIVE_0);
    }
    let again = server.request().await;
    assert_eq!(again.bytes, LOGIN_TEST);
    again.reply(&LOGIN_REFUSED);
    sleep(HOUR).await;
    assert!(server.try_request().is_none());
    let start = Instant::now();
    let call = run(&session, "players", secs(5));
    assert_eq!(call.await.unwrap(), Ok(Reply::BadPassword));
    assert_eq!(start.elapsed(), Duration::ZERO);
    sleep(secs(1)).await;
    assert!(server.try_request().is_none());
}

#[tokio::test(start_paused = true)]
async fn a_refusal_on_a_session_that_is_up_is_dropped() {
    let (session, mut server, socket) = up().await;
    let mut events = session.events();
    players(&session, &mut server, &socket, 0).await;
    assert!(socket.reply(&LOGIN_REFUSED));
    assert!(quiet(&mut events).await, "the stream has not ended");
    players(&session, &mut server, &socket, 1).await;
    assert!(quiet(&mut events).await, "the stream has not ended");
}

// Keep-alive.

#[tokio::test(start_paused = true)]
async fn a_keep_alive_goes_out_after_thirty_idle_seconds() {
    let (session, mut server, socket) = up().await;
    let start = Instant::now();
    players(&session, &mut server, &socket, 0).await;
    let keep_alive = server.request().await;
    assert_eq!(
        (keep_alive.bytes.as_slice(), keep_alive.at - start),
        (&KEEPALIVE_1[..], secs(30))
    );
    socket.reply(&reply(1, b""));
    let keep_alive = server.request().await;
    assert_eq!(
        (keep_alive.bytes, keep_alive.at - start),
        (packet::command(2, b""), secs(60))
    );
}

#[tokio::test(start_paused = true)]
async fn a_long_wait_for_an_answer_sends_nothing() {
    // The server wants a command packet every 45 s. A keep-alive during the wait
    // would cut a split answer off, so none goes out.
    let (session, mut server, socket) = up().await;
    let start = Instant::now();
    let call = run(&session, "players", secs(120));
    assert_eq!(server.request().await.bytes, COMMAND_PLAYERS_0);
    sleep_until(start + secs(90)).await;
    assert!(server.try_request().is_none(), "no packet for 90 s");
    assert!(socket.reply(&REPLY_OK_0));
    assert_eq!(call.await.unwrap(), text("OK"));
    // The keep-alive counts from the command packet, so it is long due.
    let sent = server.request().await;
    assert_eq!(
        (sent.bytes.as_slice(), sent.at - start),
        (&KEEPALIVE_1[..], secs(90))
    );
}

#[tokio::test(start_paused = true)]
async fn a_command_moves_the_keep_alive() {
    let (session, mut server, socket) = up().await;
    let start = Instant::now();
    sleep(secs(20)).await;
    players(&session, &mut server, &socket, 0).await;
    let keep_alive = server.request().await;
    assert_eq!(
        (keep_alive.bytes.as_slice(), keep_alive.at - start),
        (&KEEPALIVE_1[..], secs(50))
    );
}

#[tokio::test(start_paused = true)]
async fn a_command_after_a_keep_alive_takes_the_next_number() {
    let (session, mut server, socket) = up().await;
    assert_eq!(server.request().await.bytes, KEEPALIVE_0);
    socket.reply(&reply(0, b""));
    players(&session, &mut server, &socket, 1).await;
}

#[tokio::test(start_paused = true)]
async fn an_unanswered_keep_alive_is_sent_three_times() {
    let (_session, mut server, socket) = up().await;
    let start = Instant::now();
    for at in [30, 32, 34] {
        let sent = server.request().await;
        assert_eq!(
            (sent.bytes.as_slice(), sent.at - start),
            (&KEEPALIVE_0[..], secs(at))
        );
    }
    let again = server.request().await;
    assert_eq!(
        (again.bytes.as_slice(), again.at - start),
        (&LOGIN_TEST[..], secs(36))
    );
    assert!(!socket.reply(b"x"), "the old socket is closed");
}

#[tokio::test(start_paused = true)]
async fn a_keep_alive_answered_on_the_second_send_keeps_the_session() {
    let (session, mut server, socket) = up().await;
    let start = Instant::now();
    server.request().await;
    assert_eq!(server.request().await.at - start, secs(32));
    sleep_until(start + ms(32_500)).await;
    socket.reply(&reply(0, b""));
    sleep_until(start + secs(40)).await;
    assert!(server.try_request().is_none(), "no login");
    players(&session, &mut server, &socket, 1).await;
}

#[tokio::test(start_paused = true)]
async fn a_keep_alive_answered_by_another_number_is_not_answered() {
    let (_session, mut server, socket) = up().await;
    let start = Instant::now();
    assert_eq!(server.request().await.bytes, KEEPALIVE_0);
    socket.reply(&reply(5, b""));
    for at in [32, 34] {
        let sent = server.request().await;
        assert_eq!(
            (sent.bytes.as_slice(), sent.at - start),
            (&KEEPALIVE_0[..], secs(at))
        );
    }
}

#[tokio::test(start_paused = true)]
async fn a_message_does_not_move_the_keep_alive() {
    let (_session, mut server, socket) = up().await;
    let start = Instant::now();
    sleep(secs(20)).await;
    socket.reply(&message(0, "x"));
    assert_eq!(server.request().await.bytes, ACK_0);
    let keep_alive = server.request().await;
    assert_eq!(
        (keep_alive.bytes.as_slice(), keep_alive.at - start),
        (&KEEPALIVE_0[..], secs(30))
    );
}

#[tokio::test(start_paused = true)]
async fn a_command_waits_for_a_running_keep_alive() {
    let (session, mut server, socket) = up().await;
    let start = Instant::now();
    assert_eq!(server.request().await.bytes, KEEPALIVE_0);
    sleep_until(start + secs(31)).await;
    let call = run(&session, "players", secs(5));
    let again = server.request().await;
    assert_eq!(
        (again.bytes.as_slice(), again.at - start),
        (&KEEPALIVE_0[..], secs(32))
    );
    sleep_until(start + ms(32_500)).await;
    assert!(
        server.try_request().is_none(),
        "no command while the keep-alive runs"
    );
    socket.reply(&reply(0, b""));
    let command = server.request().await;
    assert_eq!(
        (command.bytes, command.at - start),
        (packet::command(1, b"players"), ms(32_500))
    );
    socket.reply(&reply(1, b"OK"));
    assert_eq!(call.await.unwrap(), text("OK"));
}

#[tokio::test(start_paused = true)]
async fn a_command_whose_deadline_passed_behind_a_keep_alive_is_not_sent() {
    let (session, mut server, socket) = up().await;
    let start = Instant::now();
    assert_eq!(server.request().await.bytes, KEEPALIVE_0);
    sleep_until(start + secs(31)).await;
    let call = run(&session, "kick 3", secs(1));
    assert_eq!(call.await.unwrap(), Err(Error::Timeout));
    assert_eq!(start.elapsed(), secs(32));
    assert_eq!(server.request().await.bytes, KEEPALIVE_0);
    sleep_until(start + ms(32_500)).await;
    socket.reply(&reply(0, b""));
    sleep(secs(1)).await;
    assert!(server.try_request().is_none(), "no kick 3 and no login");
    players(&session, &mut server, &socket, 1).await;
}

// Messages and events.

#[tokio::test(start_paused = true)]
async fn a_message_is_acknowledged_and_delivered() {
    let (session, mut server, socket) = up().await;
    let mut events = session.events();
    socket.reply(&message(0, "Player #3 Ann connected"));
    assert_eq!(server.request().await.bytes, ACK_0);
    assert_eq!(next(&mut events).await, line("Player #3 Ann connected"));
}

#[tokio::test(start_paused = true)]
async fn a_message_during_a_command_is_acknowledged_at_once() {
    let (session, mut server, socket) = up().await;
    let call = run(&session, "players", secs(5));
    let command = server.request().await;
    sleep(ms(100)).await;
    socket.reply(&message(0, "x"));
    let ack = server.request().await;
    assert_eq!(
        (ack.bytes.as_slice(), ack.at - command.at),
        (&ACK_0[..], ms(100))
    );
    socket.reply(&REPLY_OK_0);
    assert_eq!(call.await.unwrap(), text("OK"));
}

#[tokio::test(start_paused = true)]
async fn a_repeated_message_is_acknowledged_and_delivered_once() {
    let (session, mut server, socket) = up().await;
    let mut events = session.events();
    socket.reply(&message(0, "x"));
    socket.reply(&message(0, "x"));
    assert_eq!(server.request().await.bytes, ACK_0);
    assert_eq!(server.request().await.bytes, ACK_0);
    assert_eq!(next(&mut events).await, line("x"));
    assert!(quiet(&mut events).await);
}

#[tokio::test(start_paused = true)]
async fn a_second_login_answer_restarts_the_message_numbers() {
    let (session, _server, socket) = up().await;
    let mut events = session.events();
    socket.reply(&message(0, "logged in"));
    socket.reply(&message(1, "one"));
    assert_eq!(next(&mut events).await, line("logged in"));
    assert_eq!(next(&mut events).await, line("one"));
    // The server took a second login packet. It counts its messages from 0 again.
    socket.reply(&LOGIN_ACCEPTED);
    socket.reply(&message(0, "logged in"));
    socket.reply(&message(1, "two"));
    assert_eq!(next(&mut events).await, line("logged in"));
    assert_eq!(next(&mut events).await, line("two"));
}

#[tokio::test(start_paused = true)]
async fn a_new_message_with_the_same_text_is_delivered() {
    let (session, _server, socket) = up().await;
    let mut events = session.events();
    socket.reply(&message(0, "x"));
    socket.reply(&message(1, "x"));
    assert_eq!(next(&mut events).await, line("x"));
    assert_eq!(next(&mut events).await, line("x"));
}

#[tokio::test(start_paused = true)]
async fn an_older_message_after_a_newer_one_is_a_repeat() {
    let (session, mut server, socket) = up().await;
    let mut events = session.events();
    for seq in [0, 1, 0] {
        socket.reply(&message(seq, &format!("m{seq}")));
    }
    for ack in [ACK_0, ACK_1, ACK_0] {
        assert_eq!(server.request().await.bytes, ack);
    }
    assert_eq!(next(&mut events).await, line("m0"));
    assert_eq!(next(&mut events).await, line("m1"));
    assert!(quiet(&mut events).await);
}

#[tokio::test(start_paused = true)]
async fn a_late_message_is_still_delivered() {
    let (session, _server, socket) = up().await;
    let mut events = session.events();
    socket.reply(&message(1, "b"));
    socket.reply(&message(0, "a"));
    assert_eq!(next(&mut events).await, line("b"));
    assert_eq!(next(&mut events).await, line("a"));
    socket.reply(&message(0, "a"));
    socket.reply(&message(1, "b"));
    assert!(quiet(&mut events).await);
}

#[tokio::test(start_paused = true)]
async fn the_message_number_wraps() {
    let (session, _server, socket) = up().await;
    let mut events = session.events();
    for seq in 0..=255 {
        socket.reply(&message(seq, &format!("m{seq}")));
    }
    for seq in 0..3 {
        socket.reply(&message(seq, &format!("new{seq}")));
    }
    for seq in 0..=255 {
        assert_eq!(next(&mut events).await, line(&format!("m{seq}")));
    }
    for seq in 0..3 {
        assert_eq!(next(&mut events).await, line(&format!("new{seq}")));
    }
    socket.reply(&message(2, "new2"));
    assert!(quiet(&mut events).await);
}

#[tokio::test(start_paused = true)]
async fn a_new_login_expects_message_zero_again() {
    let (session, mut server, socket) = up().await;
    let mut events = session.events();
    socket.reply(&message(0, "a"));
    assert_eq!(next(&mut events).await, line("a"));
    assert_eq!(server.request().await.bytes, ACK_0);
    let call = run(&session, "players", secs(5));
    server.request().await;
    assert_eq!(call.await.unwrap(), Err(Error::Timeout));
    let again = accept_login(&mut server).await;
    again.reply(&message(0, "b"));
    assert_eq!(next(&mut events).await, line("b"));
}

#[tokio::test(start_paused = true)]
async fn a_message_is_split_into_lines() {
    let (session, _server, socket) = up().await;
    let mut events = session.events();
    socket.reply(&message(0, "Script Log: #1\na\r\n\nb"));
    assert_eq!(next(&mut events).await, line("Script Log: #1"));
    assert_eq!(next(&mut events).await, line("a"));
    assert_eq!(next(&mut events).await, line("b"));
    assert!(quiet(&mut events).await);
}

#[tokio::test(start_paused = true)]
async fn the_own_login_line_is_delivered() {
    let (session, _server, socket) = up().await;
    let mut events = session.events();
    socket.reply(&message(0, "RCon admin #0 (10.0.0.1:52341) logged in"));
    assert_eq!(
        next(&mut events).await,
        line("RCon admin #0 (10.0.0.1:52341) logged in")
    );
}

#[tokio::test(start_paused = true)]
async fn the_first_next_starts_the_task() {
    let (session, mut server) = session("test");
    let mut events = session.events();
    sleep(HOUR).await;
    assert!(server.try_request().is_none(), "events() starts nothing");
    let start = Instant::now();
    let reader = tokio::spawn(async move { events.next().await });
    let login = server.request().await;
    assert_eq!((login.bytes.as_slice(), login.at), (&LOGIN_TEST[..], start));
    reader.abort();
}

#[tokio::test(start_paused = true)]
async fn events_made_before_the_start_see_the_first_line() {
    let (session, mut server) = session("test");
    let mut events = session.events();
    drop(session.link());
    let socket = accept_login(&mut server).await;
    socket.reply(&message(0, "first"));
    assert_eq!(next(&mut events).await, line("first"));
}

#[tokio::test(start_paused = true)]
async fn two_streams_get_every_line() {
    let (session, _server, socket) = up().await;
    let mut a = session.events();
    let mut b = session.events();
    socket.reply(&message(0, "one"));
    socket.reply(&message(1, "two"));
    for events in [&mut a, &mut b] {
        assert_eq!(next(events).await, line("one"));
        assert_eq!(next(events).await, line("two"));
    }
}

#[tokio::test(start_paused = true)]
async fn a_slow_reader_is_told_what_it_missed() {
    let (session, _server, socket) = up().await;
    let mut slow = session.events();
    let mut fast = session.events();
    for n in 1..=1030u32 {
        socket.reply(&message(((n - 1) % 256) as u8, &format!("line {n}")));
        assert_eq!(next(&mut fast).await, line(&format!("line {n}")));
    }
    assert_eq!(next(&mut slow).await, Some(Event::Missed(6)));
    assert_eq!(next(&mut slow).await, line("line 7"));
}

#[tokio::test(start_paused = true)]
async fn a_refusal_ends_every_stream() {
    let (session, mut server) = session("test");
    let mut waiting = session.events();
    let reader = tokio::spawn(async move {
        let first = next(&mut waiting).await;
        (first, waiting)
    });
    server.request().await.reply(&LOGIN_REFUSED);
    let (first, mut waiting) = reader.await.unwrap();
    assert_eq!(first, None);
    assert_eq!(next(&mut waiting).await, None);
    let start = Instant::now();
    let mut later = session.events();
    assert_eq!(next(&mut later).await, None);
    assert_eq!(start.elapsed(), Duration::ZERO);
}

#[tokio::test(start_paused = true)]
async fn lines_before_a_refusal_are_still_read() {
    let (session, mut server) = session("test");
    let mut events = session.events();
    drop(session.link());
    let socket = server.request().await;
    socket.reply(&message(0, "a"));
    socket.reply(&message(1, "b"));
    socket.reply(&LOGIN_REFUSED);
    sleep(secs(1)).await;
    assert_eq!(next(&mut events).await, line("a"));
    assert_eq!(next(&mut events).await, line("b"));
    assert_eq!(next(&mut events).await, None);
}

// The end of the task.

#[tokio::test(start_paused = true)]
async fn the_task_ends_with_the_last_handle() {
    let (session, mut server, socket) = up().await;
    let start = Instant::now();
    let events = session.events();
    drop(session);
    let keep_alive = server.request().await;
    assert_eq!(
        (keep_alive.bytes.as_slice(), keep_alive.at - start),
        (&KEEPALIVE_0[..], secs(30))
    );
    socket.reply(&reply(0, b""));
    sleep(ms(1)).await;
    drop(events);
    sleep(ms(1)).await;
    assert!(!socket.reply(b"x"), "the socket is closed");
    sleep(HOUR).await;
    assert!(server.try_request().is_none());
}

#[tokio::test(start_paused = true)]
async fn a_link_keeps_the_task_for_its_command() {
    let (session, mut server, socket) = up().await;
    let call = run(&session, "players", secs(5));
    drop(session);
    assert_eq!(server.request().await.bytes, COMMAND_PLAYERS_0);
    socket.reply(&REPLY_OK_0);
    assert_eq!(call.await.unwrap(), text("OK"));
}

#[tokio::test(start_paused = true)]
async fn a_cancelled_command_does_not_hold_the_task() {
    let (session, mut server) = session("test");
    let call = run(&session, "players", Duration::MAX);
    let first = server.request().await;
    assert_eq!(first.bytes, LOGIN_TEST);
    call.abort();
    drop(session);
    // The running attempt goes on to its end.
    login_again(&mut server, &first).await;
    sleep(HOUR).await;
    assert!(
        server.try_request().is_none(),
        "no login after the last handle"
    );
}

#[tokio::test(start_paused = true)]
async fn a_command_cancelled_behind_a_keep_alive_is_not_sent() {
    let (session, mut server, socket) = up().await;
    let start = Instant::now();
    assert_eq!(server.request().await.bytes, KEEPALIVE_0);
    sleep_until(start + secs(31)).await;
    let call = run(&session, "kick 3", secs(5));
    sleep_until(start + ms(31_500)).await;
    call.abort();
    assert_eq!(server.request().await.bytes, KEEPALIVE_0);
    sleep_until(start + ms(32_500)).await;
    socket.reply(&reply(0, b""));
    sleep(secs(1)).await;
    assert!(server.try_request().is_none(), "kick 3 is never sent");
    players(&session, &mut server, &socket, 1).await;
}

#[tokio::test(start_paused = true)]
async fn a_command_cancelled_during_a_login_is_not_sent() {
    let (session, mut server) = session("test");
    let start = Instant::now();
    let call = run(&session, "kick 3", Duration::MAX);
    let socket = server.request().await;
    assert_eq!(socket.bytes, LOGIN_TEST);
    sleep_until(start + ms(500)).await;
    call.abort();
    drop(session);
    // The running attempt goes on to its end.
    login_again(&mut server, &socket).await;
    sleep_until(start + ms(1500)).await;
    assert!(socket.reply(&LOGIN_ACCEPTED));
    sleep(ms(1)).await;
    assert!(!socket.reply(b"x"), "the task ended and closed the socket");
    sleep(HOUR).await;
    assert!(server.try_request().is_none(), "kick 3 is never sent");
}

#[tokio::test(start_paused = true)]
async fn a_command_cancelled_while_waiting_for_a_login_sends_no_login() {
    let (session, mut server) = session("test");
    let start = Instant::now();
    drop(session.link());
    let first = server.request().await;
    assert_eq!(first.bytes, LOGIN_TEST);
    login_again(&mut server, &first).await;
    sleep_until(start + secs(3)).await;
    // The next attempt is at 5 s, before this deadline.
    let call = run(&session, "kick 3", Duration::MAX);
    sleep_until(start + secs(4)).await;
    call.abort();
    drop(session);
    sleep(HOUR).await;
    assert!(
        server.try_request().is_none(),
        "no login after the last handle"
    );
}

#[tokio::test(start_paused = true)]
async fn a_command_no_login_can_serve_does_not_hold_the_task() {
    let (session, mut server) = session("test");
    let start = Instant::now();
    drop(session.link());
    let first = server.request().await;
    assert_eq!(first.bytes, LOGIN_TEST);
    login_again(&mut server, &first).await;
    sleep_until(start + secs(3)).await;
    // The next attempt is at 5 s, after this deadline.
    let call = run(&session, "players", secs(1));
    drop(session);
    assert_eq!(call.await.unwrap(), Err(Error::Timeout));
    assert_eq!(start.elapsed(), secs(4));
    sleep(HOUR).await;
    assert!(
        server.try_request().is_none(),
        "no login after the last handle"
    );
}

#[tokio::test(start_paused = true)]
async fn a_failed_send_on_an_idle_session_is_followed_by_a_login() {
    let (session, mut server, socket) = up().await;
    let start = Instant::now();
    // The acknowledgement of this message is the send that fails.
    server.fail_next_send();
    assert!(socket.reply(&message(0, "hello")));
    let again = accept_login(&mut server).await;
    assert_eq!(again.at, start, "the next login starts at once");
    assert!(!socket.reply(&REPLY_OK_0), "the old socket is closed");
    players(&session, &mut server, &again, 0).await;
}

#[tokio::test(start_paused = true)]
async fn a_failed_send_of_a_command_is_an_io_error_and_ends_the_session() {
    let (session, mut server, _socket) = up().await;
    let start = Instant::now();
    server.fail_next_send();
    let call = run(&session, "players", secs(5));
    let denied = Err(Error::Io(std::io::ErrorKind::PermissionDenied));
    assert_eq!(call.await.unwrap(), denied);
    assert_eq!(start.elapsed(), Duration::ZERO);
    let again = accept_login(&mut server).await;
    assert_eq!(again.at, start);
    players(&session, &mut server, &again, 0).await;
}

#[tokio::test(start_paused = true)]
async fn a_failed_receive_on_an_idle_session_is_followed_by_a_login() {
    let (session, mut server, socket) = up().await;
    let start = Instant::now();
    assert!(socket.fail_recv());
    let again = accept_login(&mut server).await;
    assert_eq!(again.at, start, "the next login starts at once");
    assert!(!socket.reply(&REPLY_OK_0), "the old socket is closed");
    players(&session, &mut server, &again, 0).await;
}

#[tokio::test(start_paused = true)]
async fn a_failed_receive_during_a_command_is_an_io_error_and_ends_the_session() {
    let (session, mut server, socket) = up().await;
    let call = run(&session, "players", secs(5));
    let sent = server.request().await;
    assert_eq!(sent.bytes, packet::command(0, b"players"));
    sleep(secs(1)).await;
    assert!(socket.fail_recv());
    let denied = Err(Error::Io(std::io::ErrorKind::PermissionDenied));
    assert_eq!(call.await.unwrap(), denied);
    let again = accept_login(&mut server).await;
    assert_eq!(again.at - sent.at, secs(1), "the next login starts at once");
    players(&session, &mut server, &again, 0).await;
}

/// A current-thread runtime with a paused clock.
fn runtime() -> tokio::runtime::Runtime {
    tokio::runtime::Builder::new_current_thread()
        .enable_time()
        .start_paused(true)
        .build()
        .unwrap()
}

#[test]
fn a_command_after_its_runtime_shut_down_is_a_timeout_at_once() {
    let (session, mut server) = session("test");
    let first = runtime();
    first.block_on(async {
        drop(session.link());
        accept_login(&mut server).await;
    });
    // The task lived on this runtime and goes with it.
    drop(first);
    runtime().block_on(async {
        let start = Instant::now();
        let mut link = session.link();
        assert_eq!(link.ready().await, Ok(()));
        let request = Request::command_only("players");
        assert_eq!(link.command(request, secs(5)).await, Err(Error::Timeout));
        assert_eq!(start.elapsed(), Duration::ZERO, "nothing can answer");
        assert!(server.try_request().is_none(), "nothing is left to send");
    });
}

#[test]
fn the_idle_task_logs_in_when_an_attempt_is_due() {
    // A task that skips a due attempt spins and never yields, which hangs a test on
    // its runtime. So the scenario runs on a thread of its own, and this thread
    // bounds it in real time.
    let (done, result) = std::sync::mpsc::channel();
    std::thread::spawn(move || {
        runtime().block_on(async {
            let (session, mut server) = session("test");
            drop(session.link());
            let first = server.request().await;
            login_again(&mut server, &first).await;
            let second = server.request().await;
            let _ = done.send(second.at - first.at);
        });
    });
    let gap = result
        .recv_timeout(secs(30))
        .expect("a second login attempt without a command");
    assert_eq!(gap, secs(5));
}

#[test]
fn a_start_outside_a_runtime_does_not_break_later_starts() {
    let (session, mut server) = session("test");
    let first = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| session.link()));
    assert!(first.is_err(), "spawn needs a runtime");
    // A poisoned lock would make the next start panic. A lost task would send no login.
    runtime().block_on(async {
        drop(session.link());
        assert_eq!(server.request().await.bytes, LOGIN_TEST);
    });
}
