// Copyright 2026 Ronny Trommer <ronny@no42.org>
// SPDX-License-Identifier: MIT

#![allow(missing_docs)]

//! The client against a real Quake 3, Quake 2 or QuakeWorld server.
//! Start the server yourself, then run `make quake` with `GCON_QUAKE_ADDRESS` and
//! `GCON_QUAKE_PASSWORD` set.
//! `GCON_QUAKE_GAME` names the `Game` variant: `Quake3`, `Quake2`, `QuakeWorld` or
//! `QuakeWorldMvdsv`.
//! It defaults to `Quake3`.
//! `GCON_QUAKE_MAP` names the map the server runs.
//! It defaults to `q3dm17`, `q2dm1` or `dm4`.
//! Use a server of your own: on Quake 3 one test adds and kicks bots.
//!
//! An ioquake3 server drops requests above a burst of 10 and then one per second per
//! source address, so this file keeps its total number of sends small.
//! id's Quake 3 1.32b and old ioquake3 builds drop an rcon command within 500 ms of the
//! one before it. One client spaces its commands. The tests use a client each, so every
//! test waits first.

use std::time::Duration;

use gcon::{Client, Error, Game};

/// What the tests need to know about one game's server.
struct Server {
    game: Game,
    /// The map of the server if `GCON_QUAKE_MAP` is not set.
    map: &'static str,
    /// A command with long output, and a text its last lines hold.
    long_command: (&'static str, &'static str),
}

/// id's QuakeWorld server 2.30 has no listing longer than `serverinfo`.
const SERVERS: [Server; 4] = [
    Server {
        game: Game::Quake3,
        map: "q3dm17",
        long_command: ("cvarlist", "total cvars"),
    },
    Server {
        game: Game::Quake2,
        map: "q2dm1",
        long_command: ("cvarlist", " cvars"),
    },
    Server {
        game: Game::QuakeWorld,
        map: "dm4",
        long_command: ("serverinfo", "map "),
    },
    Server {
        game: Game::QuakeWorldMvdsv,
        map: "dm4",
        long_command: ("cvarlist", " variables"),
    },
];

fn var(name: &str) -> String {
    std::env::var(name).unwrap_or_else(|_| {
        panic!("set GCON_QUAKE_ADDRESS and GCON_QUAKE_PASSWORD to run this test: {name} is missing")
    })
}

/// The server `GCON_QUAKE_GAME` names.
fn server() -> &'static Server {
    let name = std::env::var("GCON_QUAKE_GAME").unwrap_or_else(|_| "Quake3".into());
    SERVERS
        .iter()
        .find(|server| format!("{:?}", server.game) == name)
        .unwrap_or_else(|| {
            panic!("GCON_QUAKE_GAME={name} is not Quake3, Quake2, QuakeWorld or QuakeWorldMvdsv")
        })
}

/// A new client with `password`, once the server takes an rcon command again after the
/// test before.
async fn client_with(password: &str) -> Client {
    tokio::time::sleep(Duration::from_millis(600)).await;
    Client::new(server().game, &var("GCON_QUAKE_ADDRESS"), password)
}

async fn client() -> Client {
    client_with(&var("GCON_QUAKE_PASSWORD")).await
}

#[tokio::test]
#[ignore = "needs a Quake server, see the module comment"]
async fn echo_round_trip() {
    let text = client().await.command("echo gcon-ok").await.unwrap();
    assert!(text.contains("gcon-ok"), "{text:?}");
}

/// A character outside ASCII does not turn the command into a wrong password.
#[tokio::test]
#[ignore = "needs a Quake server, see the module comment"]
async fn non_ascii_command_is_taken() {
    let reply = client().await.command("echo J\u{f6}rg").await;
    assert!(reply.is_ok(), "{reply:?}");
}

#[tokio::test]
#[ignore = "needs a Quake server, see the module comment"]
async fn long_output_arrives_whole() {
    let (command, end) = server().long_command;
    let text = client().await.command(command).await.unwrap();
    let tail: Vec<_> = text.lines().rev().take(3).collect();
    assert!(tail.iter().any(|line| line.contains(end)), "{tail:?}");
}

#[tokio::test]
#[ignore = "needs a Quake server, see the module comment"]
async fn status_reports_the_map() {
    let map = std::env::var("GCON_QUAKE_MAP").unwrap_or_else(|_| server().map.to_owned());
    let status = client().await.status().await.unwrap();
    assert_eq!(status.map.as_deref(), Some(map.as_str()));
    assert!(status.name.is_some_and(|name| !name.is_empty()));
    assert!(status.max_players.is_some());
}

/// Adds two bots and removes every bot again. Only Quake 3 has bots built in, so the
/// other games pass without a check.
#[tokio::test]
#[ignore = "needs a Quake server, see the module comment"]
async fn status_lists_the_players() {
    if server().game != Game::Quake3 {
        return;
    }
    let client = client().await;
    client.command("addbot sarge 1").await.unwrap();
    client.command("addbot grunt 1").await.unwrap();
    // A bot joins a few server frames after the command.
    tokio::time::sleep(Duration::from_secs(3)).await;
    let status = client.status().await;
    client.command("kick allbots").await.unwrap();
    let mut names: Vec<_> = status
        .unwrap()
        .players
        .into_iter()
        .map(|p| p.name)
        .collect();
    names.sort();
    assert_eq!(names, ["Grunt", "Sarge"]);
}

#[tokio::test]
#[ignore = "needs a Quake server, see the module comment"]
async fn wrong_password_is_auth() {
    let client = client_with("wrong").await;
    assert_eq!(client.command("echo x").await, Err(Error::Auth));
    // The second call is answered by the latch, without sending.
    // A QuakeWorld client does not latch, so there the server answers again.
    assert_eq!(client.command("echo x").await, Err(Error::Auth));
}
