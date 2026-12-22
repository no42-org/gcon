/*
 * Copyright 2026 Ronny Trommer <ronny@no42.org>
 * SPDX-License-Identifier: MIT
 */

//! The client against a real Quake 3 server, id's own or ioquake3.
//! Start the server yourself, then run `make quake3` with `GCON_QUAKE3_ADDRESS` and
//! `GCON_QUAKE3_PASSWORD` set. `GCON_QUAKE3_MAP` names the map the server runs.
//! It defaults to `q3dm17`. Use a server of your own: one test adds and kicks bots.
//!
//! An ioquake3 server drops requests above a burst of 10 and then one per second per
//! source address, so this file keeps its total number of sends small.
//! id's 1.32b server and old ioquake3 builds drop an rcon command within 500 ms of the
//! one before it. One client spaces its commands. The tests use a client each, so every
//! test waits first.

use std::time::Duration;

use gcon::{Client, Error, Game};

fn var(name: &str) -> String {
    std::env::var(name).unwrap_or_else(|_| {
        panic!(
            "set GCON_QUAKE3_ADDRESS and GCON_QUAKE3_PASSWORD to run this test: {name} is missing"
        )
    })
}

/// A new client, once the server takes an rcon command again after the test before.
async fn client() -> Client {
    tokio::time::sleep(Duration::from_millis(600)).await;
    Client::new(
        Game::Quake3,
        &var("GCON_QUAKE3_ADDRESS"),
        &var("GCON_QUAKE3_PASSWORD"),
    )
}

#[tokio::test]
#[ignore = "needs a Quake 3 server, see the module comment"]
async fn echo_round_trip() {
    let text = client().await.command("echo gcon-ok").await.unwrap();
    assert!(text.contains("gcon-ok"), "{text:?}");
}

#[tokio::test]
#[ignore = "needs a Quake 3 server, see the module comment"]
async fn long_output_arrives_whole() {
    let text = client().await.command("cvarlist").await.unwrap();
    // The server prints the total, then a "cvar indexes" line.
    let tail: Vec<_> = text.lines().rev().take(2).collect();
    assert!(tail.iter().any(|l| l.contains("total cvars")), "{tail:?}");
}

#[tokio::test]
#[ignore = "needs a Quake 3 server, see the module comment"]
async fn status_reports_the_map() {
    let map = std::env::var("GCON_QUAKE3_MAP").unwrap_or_else(|_| "q3dm17".to_owned());
    let status = client().await.status().await.unwrap();
    assert_eq!(status.map.as_deref(), Some(map.as_str()));
    assert!(status.name.is_some_and(|name| !name.is_empty()));
    assert!(status.max_players.is_some());
}

/// Adds two bots and removes every bot again, so run it on a server of your own.
#[tokio::test]
#[ignore = "needs a Quake 3 server, see the module comment"]
async fn status_lists_the_players() {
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
#[ignore = "needs a Quake 3 server, see the module comment"]
async fn wrong_password_is_auth() {
    tokio::time::sleep(Duration::from_millis(600)).await;
    let client = Client::new(Game::Quake3, &var("GCON_QUAKE3_ADDRESS"), "wrong");
    assert_eq!(client.command("echo x").await, Err(Error::Auth));
    // The second call is answered by the latch, without sending.
    assert_eq!(client.command("echo x").await, Err(Error::Auth));
}
