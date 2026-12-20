/*
 * Copyright 2026 Ronny Trommer <ronny@no42.org>
 * SPDX-License-Identifier: MIT
 */

#![doc = include_str!("../README.md")]

#[cfg(not(feature = "quake"))]
compile_error!("gcon needs at least one protocol family feature, for example `quake`");

mod client;
mod error;
mod game;
mod net;
mod protocol;
#[cfg(feature = "quake")]
mod quake;
mod status;
mod text;

pub use client::{Client, Event, Events};
pub use error::Error;
pub use game::Game;
pub use status::{Player, Status};
pub use text::strip_colors;
