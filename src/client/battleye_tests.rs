/*
 * Copyright 2026 Ronny Trommer <ronny@no42.org>
 * SPDX-License-Identifier: MIT
 */

//! The client with BattlEye games, on the fake network.

use super::*;
use crate::battleye::fixtures::*;
use crate::battleye::packet;
use crate::net::fake::{FakeServer, fake};
use tokio::task::JoinHandle;
use tokio::time::{sleep, timeout};

const HOUR: Duration = Duration::from_secs(3600);

fn ms(n: u64) -> Duration {
    Duration::from_millis(n)
}

fn secs(n: u64) -> Duration {
    Duration::from_secs(n)
}

fn client_for(game: Game, address: &str, password: &str) -> (Client, FakeServer) {
    let (network, server) = fake();
    (
        Client::new(game, address, password).with_network(network),
        server,
    )
}

/// An Arma 3 client for 10.0.0.5:2306 with the password `test`.
fn client() -> (Client, FakeServer) {
    client_for(Game::Arma3, "10.0.0.5:2306", "test")
}

/// Runs `command` on a clone of `client`, in a task.
fn run(client: &Client, command: &'static str) -> JoinHandle<Result<String, Error>> {
    let client = client.clone();
    tokio::spawn(async move { client.command(command).await })
}

/// Runs `status` on a clone of `client`, in a task.
fn run_status(client: &Client) -> JoinHandle<Result<Status, Error>> {
    let client = client.clone();
    tokio::spawn(async move { client.status().await })
}

/// Whether the client sends nothing for an hour.
async fn silent_for_an_hour(server: &mut FakeServer) -> bool {
    sleep(HOUR).await;
    server.try_request().is_none()
}

#[tokio::test(start_paused = true)]
async fn a_command_returns_its_answer() {
    let (client, mut server) = client();
    let call = run(&client, "players");
    let socket = accept_login(&mut server).await;
    assert_eq!(server.request().await.bytes, COMMAND_PLAYERS_0);
    assert!(socket.reply(&REPLY_OK_0));
    assert_eq!(call.await.unwrap(), Ok("OK".into()));

    let (client, mut server) = client_for(Game::Arma2, "10.0.0.5", "test");
    let _call = run(&client, "players");
    let login = server.request().await;
    assert_eq!(login.bytes, LOGIN_TEST);
    assert_eq!((login.host.as_str(), login.port), ("10.0.0.5", 2302));
}

#[tokio::test(start_paused = true)]
async fn a_game_without_a_default_port_needs_one() {
    for game in [Game::Arma3, Game::DayZ] {
        let (client, mut server) = client_for(game, "10.0.0.5", "test");
        let invalid = Error::Invalid("this game has no default port");
        assert_eq!(client.command("players").await, Err(invalid.clone()));
        assert_eq!(client.status().await, Err(invalid));
        assert_eq!(timeout(HOUR, client.events().next()).await, Ok(None));
        assert!(server.try_request().is_none(), "{game:?}");
    }
}

#[tokio::test(start_paused = true)]
async fn commands_are_a_hundred_milliseconds_apart() {
    let (client, mut server) = client();
    let first = run(&client, "a");
    let second = run(&client, "b");
    let socket = accept_login(&mut server).await;
    let a = server.request().await;
    assert_eq!(a.bytes, packet::command(0, b"a"));
    assert!(socket.reply(&reply(0, b"A")));
    let b = server.request().await;
    assert_eq!(b.bytes, packet::command(1, b"b"));
    assert!(socket.reply(&reply(1, b"B")));
    assert_eq!(b.at - a.at, ms(100));
    assert_eq!(first.await.unwrap(), Ok("A".into()));
    assert_eq!(second.await.unwrap(), Ok("B".into()));
}

#[tokio::test(start_paused = true)]
async fn clones_share_one_session() {
    let (client, mut server) = client();
    let clone = client.clone();
    let first = run(&client, "a");
    let socket = accept_login(&mut server).await;
    assert_eq!(server.request().await.bytes, packet::command(0, b"a"));
    assert!(socket.reply(&reply(0, b"A")));
    assert_eq!(first.await.unwrap(), Ok("A".into()));
    let second = run(&clone, "b");
    // A second login would show here in place of the command.
    assert_eq!(server.request().await.bytes, packet::command(1, b"b"));
    assert!(socket.reply(&reply(1, b"B")));
    assert_eq!(second.await.unwrap(), Ok("B".into()));
}

#[tokio::test(start_paused = true)]
async fn a_wrong_password_latches_all_clones() {
    let (client, mut server) = client();
    let clone = client.clone();
    let call = run(&client, "players");
    let login = server.request().await;
    assert_eq!(login.bytes, LOGIN_TEST);
    assert!(login.reply(&LOGIN_REFUSED));
    assert_eq!(call.await.unwrap(), Err(Error::Auth));
    assert_eq!(clone.command("players").await, Err(Error::Auth));
    assert!(silent_for_an_hour(&mut server).await);
}

#[tokio::test(start_paused = true)]
async fn a_queued_command_sees_the_latch() {
    let (client, mut server) = client();
    let first = run(&client, "a");
    let second = run(&client, "b");
    let login = server.request().await;
    assert_eq!(login.bytes, LOGIN_TEST);
    assert!(login.reply(&LOGIN_REFUSED));
    assert_eq!(first.await.unwrap(), Err(Error::Auth));
    assert_eq!(second.await.unwrap(), Err(Error::Auth));
    assert!(silent_for_an_hour(&mut server).await);
}

#[tokio::test(start_paused = true)]
async fn an_empty_password_is_auth_and_sends_nothing() {
    let (client, mut server) = client_for(Game::Arma3, "10.0.0.5:2306", "");
    assert_eq!(client.command("players").await, Err(Error::Auth));
    assert_eq!(client.status().await, Err(Error::Auth));
    assert!(silent_for_an_hour(&mut server).await);
}

#[tokio::test(start_paused = true)]
async fn invalid_input_sends_nothing() {
    let long_password = "p".repeat(33);
    let long_command = "a".repeat(1392);
    let cases = [
        ("10.0.0.5:2306", "test", ""),
        ("10.0.0.5:2306", "test", long_command.as_str()),
        ("10.0.0.5:2306", long_password.as_str(), "players"),
        ("10.0.0.5:0", "test", "players"),
    ];
    for (address, password, command) in cases {
        let (client, mut server) = client_for(Game::Arma3, address, password);
        let result = client.command(command).await;
        assert!(
            matches!(result, Err(Error::Invalid(_))),
            "{address} {command:.8}"
        );
        assert!(
            silent_for_an_hour(&mut server).await,
            "{address} {command:.8}"
        );
    }
}

/// Takes every datagram already sent and checks that each is a login packet.
fn only_logins(server: &mut FakeServer) {
    while let Some(request) = server.try_request() {
        assert_eq!(request.bytes, LOGIN_TEST, "only login packets");
    }
}

#[tokio::test(start_paused = true)]
async fn a_silent_server_is_a_timeout() {
    let (client, mut server) = client();
    let start = Instant::now();
    assert_eq!(client.command("players").await, Err(Error::Timeout));
    assert_eq!(start.elapsed(), secs(5));
    assert_eq!(server.request().await.bytes, LOGIN_TEST);
    sleep(secs(10)).await;
    only_logins(&mut server);
}

#[tokio::test(start_paused = true)]
async fn a_local_socket_error_is_reported_at_once() {
    let (client, mut server) = client();
    server.fail_next_open();
    let start = Instant::now();
    assert_eq!(
        client.command("players").await,
        Err(Error::Io(std::io::ErrorKind::PermissionDenied))
    );
    assert_eq!(start.elapsed(), Duration::ZERO);
    assert!(server.try_request().is_none(), "nothing was sent");
}

#[tokio::test(start_paused = true)]
async fn a_host_name_that_does_not_resolve_is_a_timeout() {
    let (client, mut server) = client();
    server.set_unresolved(true);
    let start = Instant::now();
    assert_eq!(client.command("players").await, Err(Error::Timeout));
    assert_eq!(start.elapsed(), secs(5));
    assert!(server.try_request().is_none(), "nothing was sent");

    // The name resolves from now on. The next attempt finds the server.
    server.set_unresolved(false);
    let call = run(&client, "players");
    let socket = accept_login(&mut server).await;
    assert_eq!(server.request().await.bytes, COMMAND_PLAYERS_0);
    assert!(socket.reply(&REPLY_OK_0));
    assert_eq!(call.await.unwrap(), Ok("OK".into()));
}

#[tokio::test(start_paused = true)]
async fn the_timeout_bounds_the_wait_for_the_login() {
    let (client, mut server) = client();
    let client = client.with_timeout(secs(1));
    let start = Instant::now();
    assert_eq!(client.command("a").await, Err(Error::Timeout));
    assert_eq!(start.elapsed(), secs(1));
    // The failed wait counts as a send, so the next call waits one gap before its own.
    let next = Instant::now();
    assert_eq!(client.command("b").await, Err(Error::Timeout));
    assert_eq!(next.elapsed(), ms(100) + secs(1));
    sleep(secs(10)).await;
    only_logins(&mut server);
}

#[tokio::test(start_paused = true)]
async fn a_command_dropped_during_the_login_is_never_sent() {
    let (client, mut server) = client();
    let call = run(&client, "a");
    let login = server.request().await;
    assert_eq!(login.bytes, LOGIN_TEST);
    sleep(ms(500)).await;
    call.abort();
    assert!(call.await.unwrap_err().is_cancelled());
    assert!(login.reply(&LOGIN_ACCEPTED));
    sleep(secs(1)).await;
    assert!(
        server.try_request().is_none(),
        "the dropped command is not sent"
    );

    let next = run(&client, "b");
    assert_eq!(server.request().await.bytes, packet::command(0, b"b"));
    assert!(login.reply(&reply(0, b"B")));
    assert_eq!(next.await.unwrap(), Ok("B".into()));
}

#[tokio::test(start_paused = true)]
async fn commands_after_a_slow_login_are_a_hundred_milliseconds_apart() {
    let (client, mut server) = client();
    let first = run(&client, "a");
    let second = run(&client, "b");
    let login = server.request().await;
    sleep(ms(150)).await;
    assert!(login.reply(&LOGIN_ACCEPTED));
    let a = server.request().await;
    assert_eq!(a.bytes, packet::command(0, b"a"));
    assert_eq!(a.at - login.at, ms(150));
    assert!(login.reply(&reply(0, b"A")));
    let b = server.request().await;
    assert_eq!(b.bytes, packet::command(1, b"b"));
    assert_eq!(b.at - a.at, ms(100));
    assert!(login.reply(&reply(1, b"B")));
    assert_eq!(first.await.unwrap(), Ok("A".into()));
    assert_eq!(second.await.unwrap(), Ok("B".into()));
}

#[tokio::test(start_paused = true)]
async fn the_deadline_counts_from_the_command_packet() {
    let (client, mut server) = client();
    let start = Instant::now();
    let call = run(&client, "a");
    let login = server.request().await;
    sleep(ms(500)).await;
    assert!(login.reply(&LOGIN_ACCEPTED));
    let sent = server.request().await;
    assert_eq!(sent.bytes, packet::command(0, b"a"));
    assert_eq!(sent.at - start, ms(500));
    assert_eq!(call.await.unwrap(), Err(Error::Timeout));
    assert_eq!(sent.at.elapsed(), secs(5));
}

#[tokio::test(start_paused = true)]
async fn the_timeout_setting_bounds_the_command() {
    let (client, mut server) = client();
    let client = client.with_timeout(secs(1));
    let first = run(&client, "a");
    let socket = accept_login(&mut server).await;
    assert_eq!(server.request().await.bytes, packet::command(0, b"a"));
    assert!(socket.reply(&reply(0, b"A")));
    assert_eq!(first.await.unwrap(), Ok("A".into()));

    let second = run(&client, "b");
    let sent = server.request().await;
    assert_eq!(sent.bytes, packet::command(1, b"b"));
    assert_eq!(second.await.unwrap(), Err(Error::Timeout));
    assert_eq!(sent.at.elapsed(), secs(1));
}

#[tokio::test(start_paused = true)]
async fn a_dropped_call_still_finishes_its_exchange() {
    let (client, mut server) = client();
    let call = run(&client, "a");
    let socket = accept_login(&mut server).await;
    assert_eq!(server.request().await.bytes, packet::command(0, b"a"));
    call.abort();
    assert!(call.await.unwrap_err().is_cancelled());
    assert!(socket.reply(&reply(0, b"A")));

    let next = run(&client, "b");
    assert_eq!(server.request().await.bytes, packet::command(1, b"b"));
    assert!(socket.reply(&reply(1, b"B")));
    assert_eq!(next.await.unwrap(), Ok("B".into()));
}

#[tokio::test(start_paused = true)]
async fn status_lists_the_players() {
    let (client, mut server) = client();
    let status = run_status(&client);
    let socket = accept_login(&mut server).await;
    assert_eq!(server.request().await.bytes, COMMAND_PLAYERS_0);
    let (head, tail) = PLAYERS.split_at(PLAYERS.len() / 2);
    assert!(socket.reply(&part(0, 2, 0, head.as_bytes())));
    assert!(socket.reply(&part(0, 2, 1, tail.as_bytes())));
    let status = status.await.unwrap().unwrap();
    assert_eq!(status.players.len(), 6);
    assert_eq!(status.players[0].name, "Bravo17");
    assert_eq!(status.name, None);
    assert_eq!(status.map, None);
    assert_eq!(status.max_players, None);
}

#[tokio::test(start_paused = true)]
async fn status_calls_share_one_query() {
    let (client, mut server) = client();
    let calls = [
        run_status(&client),
        run_status(&client),
        run_status(&client),
    ];
    let socket = accept_login(&mut server).await;
    assert_eq!(server.request().await.bytes, COMMAND_PLAYERS_0);
    assert!(socket.reply(&reply(0, PLAYERS_EMPTY.as_bytes())));
    for call in calls {
        assert_eq!(call.await.unwrap(), Ok(Status::default()));
    }
    sleep(secs(1)).await;
    assert!(server.try_request().is_none());
}

#[tokio::test(start_paused = true)]
async fn status_takes_a_turn_with_commands() {
    let (client, mut server) = client();
    let command = run(&client, "a");
    let status = run_status(&client);
    let socket = accept_login(&mut server).await;
    let a = server.request().await;
    assert_eq!(a.bytes, packet::command(0, b"a"));
    assert!(socket.reply(&reply(0, b"A")));
    let players = server.request().await;
    assert_eq!(players.bytes, packet::command(1, b"players"));
    assert_eq!(players.at - a.at, ms(100));
    assert!(socket.reply(&reply(1, PLAYERS_EMPTY.as_bytes())));
    assert_eq!(command.await.unwrap(), Ok("A".into()));
    assert_eq!(status.await.unwrap(), Ok(Status::default()));
}

#[tokio::test(start_paused = true)]
async fn status_with_a_latched_password_sends_nothing() {
    let (client, mut server) = client();
    let call = run(&client, "players");
    assert!(server.request().await.reply(&LOGIN_REFUSED));
    assert_eq!(call.await.unwrap(), Err(Error::Auth));
    assert_eq!(client.status().await, Err(Error::Auth));
    assert!(silent_for_an_hour(&mut server).await);
}

#[tokio::test(start_paused = true)]
async fn status_of_unexpected_text_is_a_protocol_error() {
    let (client, mut server) = client();
    let status = run_status(&client);
    let socket = accept_login(&mut server).await;
    assert_eq!(server.request().await.bytes, COMMAND_PLAYERS_0);
    assert!(socket.reply(&reply(0, b"Unknown command")));
    assert_eq!(status.await.unwrap(), Err(Error::Protocol));
}

#[tokio::test(start_paused = true)]
async fn status_is_not_asked_twice() {
    let (client, mut server) = client();
    let status = run_status(&client);
    accept_login(&mut server).await;
    assert_eq!(server.request().await.bytes, COMMAND_PLAYERS_0);
    assert_eq!(status.await.unwrap(), Err(Error::Timeout));
    // The session logs in again, unanswered, and asks nothing else.
    sleep(secs(10)).await;
    while let Some(request) = server.try_request() {
        assert_eq!(request.bytes, LOGIN_TEST);
    }
}

#[tokio::test(start_paused = true)]
async fn events_deliver_pushed_lines() {
    let (client, mut server) = client();
    let mut events = client.events();
    let (event, _) = tokio::join!(events.next(), async {
        let socket = accept_login(&mut server).await;
        assert!(socket.reply(&message(0, "RCon admin #0 logged in")));
    });
    assert_eq!(event, Some(Event::Line("RCon admin #0 logged in".into())));
    assert_eq!(server.request().await.bytes, ACK_0);
}

#[tokio::test(start_paused = true)]
async fn events_end_after_a_refused_password() {
    let (client, mut server) = client();
    let mut events = client.events();
    let (event, _) = tokio::join!(events.next(), async {
        let login = server.request().await;
        assert_eq!(login.bytes, LOGIN_TEST);
        assert!(login.reply(&LOGIN_REFUSED));
    });
    assert_eq!(event, None);
    assert_eq!(client.command("players").await, Err(Error::Auth));
    assert!(silent_for_an_hour(&mut server).await);
}

#[tokio::test(start_paused = true)]
async fn events_keep_the_session_after_the_client_is_dropped() {
    let (client, mut server) = client();
    let clone = client.clone();
    let mut events = client.events();
    drop(client);
    drop(clone);
    let (event, socket) = tokio::join!(events.next(), async {
        let socket = accept_login(&mut server).await;
        assert!(socket.reply(&message(0, "hi")));
        socket
    });
    assert_eq!(event, Some(Event::Line("hi".into())));
    assert_eq!(server.request().await.bytes, ACK_0);
    drop(events);
    sleep(ms(1)).await;
    assert!(!socket.reply(&message(1, "late")), "the socket is closed");
}

#[tokio::test(start_paused = true)]
async fn events_of_a_malformed_address_end_at_once() {
    let (client, mut server) = client_for(Game::Arma3, "a b", "test");
    assert_eq!(timeout(HOUR, client.events().next()).await, Ok(None));
    assert!(server.try_request().is_none());
}

#[tokio::test(start_paused = true)]
async fn quote_refuses_a_name_with_a_space() {
    let (client, _server) = client();
    assert!(matches!(client.quote("a b"), Err(Error::Invalid(_))));
    assert_eq!(client.quote("Bravo17"), Ok("Bravo17".into()));
}

#[test]
fn new_and_events_work_outside_a_runtime() {
    let client = Client::new(Game::Arma3, "10.0.0.5:2306", "test");
    drop(client.events());
}

#[test]
fn debug_shows_no_password() {
    let text = format!(
        "{:?}",
        Client::new(Game::Arma3, "10.0.0.5:2306", "s3cret-pw")
    );
    assert!(!text.contains("s3cret-pw"));
    assert!(text.contains("10.0.0.5:2306"));
}
