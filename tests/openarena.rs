/*
 * Copyright 2026 Ronny Trommer <ronny@no42.org>
 * SPDX-License-Identifier: MIT
 */

//! The client against a real OpenArena server. Start it with `make integration`.
//!
//! The server drops requests above a burst of 10 and then one per second per
//! source address, so this file keeps its total number of sends small.

use gcon::{Client, Error, Game};

fn client(password: &str) -> Client {
    let address = std::env::var("GCON_OPENARENA").unwrap_or_else(|_| "127.0.0.1:27960".to_owned());
    Client::new(Game::OpenArena, &address, password)
}

#[tokio::test]
#[ignore = "needs the OpenArena server from compose.yml"]
async fn echo_round_trip() {
    let text = client("gcon-test").command("echo gcon-ok").await.unwrap();
    assert!(text.contains("gcon-ok"), "{text:?}");
}

#[tokio::test]
#[ignore = "needs the OpenArena server from compose.yml"]
async fn long_output_arrives_whole() {
    let text = client("gcon-test").command("cvarlist").await.unwrap();
    // ioquake3 prints the total, then a "cvar indexes" line.
    let tail: Vec<_> = text.lines().rev().take(2).collect();
    assert!(tail.iter().any(|l| l.contains("total cvars")), "{tail:?}");
}

#[tokio::test]
#[ignore = "needs the OpenArena server from compose.yml"]
async fn status_reports_the_map() {
    let status = client("gcon-test").status().await.unwrap();
    assert_eq!(status.map.as_deref(), Some("oa_dm1"));
    assert!(status.max_players.is_some());
}

#[tokio::test]
#[ignore = "needs the OpenArena server from compose.yml"]
async fn wrong_password_is_auth() {
    let client = client("wrong");
    assert_eq!(client.command("echo x").await, Err(Error::Auth));
    // The second call is answered by the latch, without sending.
    assert_eq!(client.command("echo x").await, Err(Error::Auth));
}

#[tokio::test]
#[ignore = "needs the OpenArena server from compose.yml"]
async fn command_and_status_interleave() {
    let client = client("gcon-test");
    // The ten status calls share one running query, so the server sees far
    // fewer than ten status requests.
    let mut tasks = Vec::new();
    for i in 0..13 {
        let client = client.clone();
        tasks.push(tokio::spawn(async move {
            if i % 4 == 3 {
                client.command("echo x").await.map(drop)
            } else {
                client.status().await.map(drop)
            }
        }));
    }
    for task in tasks {
        assert_eq!(task.await.unwrap(), Ok(()));
    }
}
