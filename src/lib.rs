/*
 * Copyright 2026 Ronny Trommer <ronny@no42.org>
 * SPDX-License-Identifier: MIT
 */

// The README example uses a Quake game.
#![cfg_attr(feature = "quake", doc = include_str!("../README.md"))]
#![cfg_attr(
    not(feature = "quake"),
    doc = "RCON client library for retro game servers."
)]

#[cfg(not(any(
    feature = "quake",
    feature = "goldsrc",
    feature = "source",
    feature = "battleye"
)))]
compile_error!("gcon needs at least one protocol family feature, for example `quake`");

#[cfg(any(feature = "goldsrc", feature = "source"))]
mod a2s;
#[cfg(feature = "battleye")]
mod battleye;
mod client;
mod error;
mod game;
#[cfg(feature = "goldsrc")]
mod goldsrc;
mod net;
mod protocol;
#[cfg(feature = "quake")]
mod quake;
mod reply;
#[cfg(feature = "source")]
mod source;
mod status;
mod text;

pub use client::{Client, Event, Events};
pub use error::Error;
pub use game::Game;
pub use status::{Player, Status};
pub use text::strip_colors;
