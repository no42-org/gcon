/*
 * Copyright 2026 Ronny Trommer <ronny@no42.org>
 * SPDX-License-Identifier: MIT
 */

//! The client against a real GoldSrc server (Half-Life or Counter-Strike 1.6).
//! Start the server yourself, then run `make hlds` with `GCON_HLDS_ADDRESS` and
//! `GCON_HLDS_PASSWORD` set.
//!
//! There is no wrong-password test, because a real server counts it toward a ban.

use gcon::{Client, Game};

fn client() -> Client {
    let var = |name| {
        std::env::var(name).unwrap_or_else(|_| {
            panic!(
                "set GCON_HLDS_ADDRESS and GCON_HLDS_PASSWORD to run this test: {name} is missing"
            )
        })
    };
    Client::new(
        Game::OtherGoldSrc,
        &var("GCON_HLDS_ADDRESS"),
        &var("GCON_HLDS_PASSWORD"),
    )
}

#[tokio::test]
#[ignore = "needs a GoldSrc server, see the module comment"]
async fn echo_round_trip() {
    let text = client().command("echo gcon").await.unwrap();
    assert!(text.contains("gcon"), "{text:?}");
}

#[tokio::test]
#[ignore = "needs a GoldSrc server, see the module comment"]
async fn unknown_command_is_empty_or_text() {
    let result = client().command("gcon_no_such_command").await;
    assert!(result.is_ok(), "{result:?}");
}

#[tokio::test]
#[ignore = "needs a GoldSrc server, see the module comment"]
async fn long_output_arrives_whole() {
    let text = client().command("cvarlist").await.unwrap();
    // ReHLDS ends the list with "%3i Total CVars\nCvarList ? for syntax\n".
    assert!(text.contains("Total CVars"), "{text:?}");
    assert!(text.ends_with("CvarList ? for syntax\n"), "{text:?}");
}

#[tokio::test]
#[ignore = "needs a GoldSrc server, see the module comment"]
async fn status_reports_a_map() {
    let status = client().status().await.unwrap();
    assert!(status.map.is_some_and(|map| !map.is_empty()));
}
