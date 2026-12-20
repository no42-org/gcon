/*
 * Copyright 2026 Ronny Trommer <ronny@no42.org>
 * SPDX-License-Identifier: MIT
 */

// Goes away once the client uses everything.
#![allow(dead_code)]

//! RCON client library for retro game servers.
//!
//! Each protocol family lives behind a Cargo feature.
//! The `quake` feature is enabled by default.

#[cfg(not(feature = "quake"))]
compile_error!("gcon needs at least one protocol family feature, for example `quake`");

mod client;
mod error;
mod game;
mod net;
#[cfg(feature = "quake")]
mod quake;
mod status;
mod text;

pub use client::{Client, Event, Events};
pub use error::Error;
pub use game::Game;
pub use status::{Player, Status};
pub use text::strip_colors;
