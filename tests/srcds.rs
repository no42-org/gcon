/*
 * Copyright 2026 Ronny Trommer <ronny@no42.org>
 * SPDX-License-Identifier: MIT
 */

//! The client against a real Source server (SRCDS).
//! Start the server yourself, then run `make srcds` with `GCON_SRCDS_ADDRESS` and
//! `GCON_SRCDS_PASSWORD` set.
//! `GCON_SRCDS_GAME` names the `Game` variant, such as `CounterStrike2`.
//! It defaults to `OtherSource`.
//!
//! There is no wrong-password test, because a real server counts it toward a ban.

use gcon::{Client, Error, Game};

const GAMES: [Game; 9] = [
    Game::CounterStrikeSource,
    Game::DayOfDefeatSource,
    Game::TeamFortress2,
    Game::HalfLife2Deathmatch,
    Game::GarrysMod,
    Game::Left4Dead2,
    Game::CounterStrikeGlobalOffensive,
    Game::CounterStrike2,
    Game::OtherSource,
];

fn client() -> Client {
    let var = |name| {
        std::env::var(name).unwrap_or_else(|_| {
            panic!(
                "set GCON_SRCDS_ADDRESS and GCON_SRCDS_PASSWORD to run this test: {name} is missing"
            )
        })
    };
    let name = std::env::var("GCON_SRCDS_GAME").unwrap_or_else(|_| "OtherSource".into());
    let game = GAMES
        .into_iter()
        .find(|game| format!("{game:?}") == name)
        .unwrap_or_else(|| panic!("GCON_SRCDS_GAME={name} is not one of {GAMES:?}"));
    Client::new(
        game,
        &var("GCON_SRCDS_ADDRESS"),
        &var("GCON_SRCDS_PASSWORD"),
    )
}

#[tokio::test]
#[ignore = "needs a Source server, see the module comment"]
async fn commands_on_one_client() {
    // One client for all steps, so a mistyped password is sent once and then latches.
    let client = client();

    let text = match client.command("echo gcon").await {
        Err(Error::Auth) => panic!(
            "the server refused the password or closed the connection. \
             Fix GCON_SRCDS_PASSWORD before the next run: Source 1 bans an address after \
             5 wrong passwords in 30 seconds or 10 in total, and CS2 locks it out after 5"
        ),
        result => result.unwrap(),
    };
    assert!(text.contains("gcon"), "{text:?}");

    let result = client.command("sv_gravity 800").await;
    assert!(result.is_ok(), "{result:?}");

    // Source 1 splits this reply over several packets. CS2 sends it as one.
    // The last line is not verified against a real server. If it differs, fix this assertion.
    let text = client.command("cvarlist").await.unwrap();
    assert!(text.len() > 8 * 1024, "{} bytes", text.len());
    let last = text.trim_end().lines().last().unwrap_or_default();
    assert!(last.contains("total convars/concommands"), "{last:?}");

    // Each reply belongs to its own command, also with the connection kept.
    for n in 0..10 {
        let text = client.command(&format!("echo {n}")).await.unwrap();
        assert_eq!(text.trim(), n.to_string());
    }
}

#[tokio::test]
#[ignore = "needs a Source server, see the module comment"]
async fn status_reports_a_map() {
    // A status query sends no password.
    let status = client().status().await.unwrap();
    assert!(status.map.is_some_and(|map| !map.is_empty()));
}
