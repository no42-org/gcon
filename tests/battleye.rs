/*
 * Copyright 2026 Ronny Trommer <ronny@no42.org>
 * SPDX-License-Identifier: MIT
 */

//! The client against a real BattlEye server (Arma 2, Arma 3 or DayZ).
//! Start the server yourself, then run `make battleye` with `GCON_BATTLEYE_ADDRESS` and
//! `GCON_BATTLEYE_PASSWORD` set.
//! `GCON_BATTLEYE_GAME` names the `Game` variant: `Arma2`, `Arma3` or `DayZ`.
//! It defaults to `Arma3`.
//!
//! Arma 3 and DayZ have no default port, so the address needs the `RConPort`
//! from `BEServer_x64.cfg`, as in `192.168.1.20:2310`.
//!
//! There is no wrong-password test, because a lockout on a real server is not ruled out.

use std::time::Duration;

use gcon::{Client, Event, Game};
use tokio::time::timeout;

const GAMES: [Game; 3] = [Game::Arma2, Game::Arma3, Game::DayZ];

fn client() -> Client {
    let var = |name| {
        std::env::var(name).unwrap_or_else(|_| {
            panic!(
                "set GCON_BATTLEYE_ADDRESS and GCON_BATTLEYE_PASSWORD to run this test: {name} is missing"
            )
        })
    };
    let name = std::env::var("GCON_BATTLEYE_GAME").unwrap_or_else(|_| "Arma3".into());
    let game = GAMES
        .into_iter()
        .find(|game| format!("{game:?}") == name)
        .unwrap_or_else(|| panic!("GCON_BATTLEYE_GAME={name} is not one of {GAMES:?}"));
    Client::new(
        game,
        &var("GCON_BATTLEYE_ADDRESS"),
        &var("GCON_BATTLEYE_PASSWORD"),
    )
}

#[tokio::test]
#[ignore = "needs a BattlEye server, see the module comment"]
async fn commands_and_events_on_one_client() {
    let client = client();
    // The stream comes first, so no line is missed. The first call below starts the session.
    let mut events = client.events();

    let version = client.command("version").await.unwrap();
    assert!(!version.trim().is_empty(), "{version:?}");

    let status = client.status().await;
    assert!(status.is_ok(), "{status:?}");

    let result = client.command("say -1 gcon test").await;
    assert!(result.is_ok(), "{result:?}");

    // The server announces this login and echoes the `say` to every RCon client.
    let (mut logged_in, mut said) = (false, false);
    let seen = timeout(Duration::from_secs(5), async {
        while !(logged_in && said) {
            match events.next().await {
                Some(Event::Line(line)) => {
                    logged_in |= line.ends_with("logged in");
                    said |= line.contains("gcon test");
                }
                Some(_) => {}
                None => panic!("the event stream ended: the server refused the password"),
            }
        }
    })
    .await;
    assert!(
        seen.is_ok(),
        "within 5 s: logged in line {logged_in}, say line {said}"
    );
}
